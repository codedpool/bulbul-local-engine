// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! A backend that is a local HTTP server with an OpenAI-style
//! `/v1/audio/transcriptions` endpoint: llama.cpp's `llama-server`.
//!
//! The server listens on 127.0.0.1 only, on a free port, behind a random key
//! made for that one run.
//!
//! Flags and endpoints as of llama.cpp b13368:
//! https://github.com/ggml-org/llama.cpp/blob/b13368/tools/server/README.md

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Child;

use crate::backend::{Backend, BoxFuture, Hardware, InstalledModel};
use crate::error::{Error, Result};
use crate::process::{self, Tail};
use crate::transcriber::{Audio, Transcript};

const HEALTH_POLL: Duration = Duration::from_millis(200);
/// Room for the prompt, the audio and the transcript of one piece. Without a
/// limit the server sizes itself for the model's longest conversation.
const CONTEXT_TOKENS: &str = "8192";

/// The programs for llama.cpp on this computer.
pub struct LlamaPrograms {
    /// A CPU-only build.
    pub cpu: Option<PathBuf>,
    /// A Vulkan or Metal build.
    pub gpu: Option<PathBuf>,
    /// Where the server may keep files of its own.
    pub cache: PathBuf,
}

struct Running {
    child: Child,
    tail: Tail,
    url: String,
    key: String,
}

pub struct LlamaBackend {
    programs: LlamaPrograms,
    client: reqwest::Client,
    running: Option<Running>,
}

impl LlamaBackend {
    pub fn new(programs: LlamaPrograms) -> Result<Self> {
        let client = reqwest::Client::builder()
            // A proxy setting must never send a loopback request elsewhere.
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| Error::Engine(format!("couldn't set up the local connection: {e}")))?;
        Ok(LlamaBackend { programs, client, running: None })
    }

    /// The program and arguments for this hardware.
    fn command_line(&self, model: &InstalledModel, hw: Hardware, port: u16) -> Result<(PathBuf, Vec<OsString>)> {
        let chosen = match hw {
            Hardware::Gpu => self.programs.gpu.as_ref(),
            Hardware::Cpu => self.programs.cpu.as_ref().or(self.programs.gpu.as_ref()),
        };
        let program = chosen.ok_or_else(|| Error::Unsupported("llama.cpp isn't installed".into()))?.clone();

        let mut args: Vec<OsString> = Vec::new();
        let mut push = |a: &str, v: OsString| {
            args.push(a.into());
            args.push(v);
        };
        push("-m", model.path("model")?.into());
        push("--mmproj", model.path("mmproj")?.into());
        push("--host", "127.0.0.1".into());
        push("--port", port.to_string().into());
        push("-c", CONTEXT_TOKENS.into());
        push("-np", "1".into());
        if let Some(n) = model.num_threads {
            push("-t", n.to_string().into());
        }
        if hw == Hardware::Cpu {
            push("--device", "none".into());
            args.push("--no-mmproj-offload".into());
        }
        args.push("--offline".into());
        args.push("--no-ui".into());
        Ok((program, args))
    }

    async fn start(&self, model: &InstalledModel, hw: Hardware) -> Result<Running> {
        let port = free_port()?;
        let key = random_key()?;
        let (program, args) = self.command_line(model, hw, port)?;

        let mut cmd = process::command(&program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        // In the environment, not on the command line, where any user could read it.
        cmd.env("LLAMA_API_KEY", &key).env("LLAMA_CACHE", &self.programs.cache);
        if cfg!(unix) {
            if let Some(dir) = program.parent() {
                cmd.env("LD_LIBRARY_PATH", dir);
            }
        }
        let (child, tail) = process::spawn(cmd, &program)?;
        Ok(Running { child, tail, url: format!("http://127.0.0.1:{port}"), key })
    }

    /// Waits for the model to finish loading. The caller bounds the time.
    async fn until_healthy(&self, running: &mut Running) -> Result<()> {
        let health = format!("{}/health", running.url);
        loop {
            if let Ok(Some(status)) = running.child.try_wait() {
                let gone = Error::WorkerGone(format!("llama.cpp exited while loading ({status})"));
                return Err(running.tail.annotate(gone));
            }
            // Refused while starting, 503 while loading.
            if self.client.get(&health).send().await.is_ok_and(|r| r.status().is_success()) {
                return Ok(());
            }
            tokio::time::sleep(HEALTH_POLL).await;
        }
    }

    async fn request(&self, running: &Running, audio: &Audio, language: Option<&str>) -> Result<Transcript> {
        let gone = |e: reqwest::Error| running.tail.annotate(Error::WorkerGone(e.to_string()));
        let file = reqwest::multipart::Part::bytes(wav_bytes(audio))
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| Error::Engine(e.to_string()))?;
        let mut form = reqwest::multipart::Form::new().part("file", file).text("temperature", "0");
        if let Some(l) = language {
            form = form.text("language", l.to_string());
        }
        let response = self
            .client
            .post(format!("{}/v1/audio/transcriptions", running.url))
            .bearer_auth(&running.key)
            .multipart(form)
            .send()
            .await
            .map_err(gone)?;
        let status = response.status();
        let body = response.bytes().await.map_err(gone)?;
        if !status.is_success() {
            let message = String::from_utf8_lossy(&body);
            return Err(Error::Engine(format!(
                "llama.cpp answered {}: {}",
                status.as_u16(),
                message.chars().take(300).collect::<String>()
            )));
        }
        let reply: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| Error::Engine(format!("llama.cpp sent an unreadable reply: {e}")))?;
        let text = reply["text"].as_str().ok_or_else(|| Error::Engine("llama.cpp sent no text".into()))?;
        Ok(Transcript { text: strip_wrapping(text), language: language.map(str::to_string) })
    }
}

impl Backend for LlamaBackend {
    fn load<'a>(&'a mut self, model: &'a InstalledModel, hw: Hardware) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.running = None;
            let mut running = self.start(model, hw).await?;
            self.until_healthy(&mut running).await?;
            self.running = Some(running);
            Ok(())
        })
    }

    fn transcribe<'a>(&'a mut self, audio: &'a Audio, language: Option<&'a str>) -> BoxFuture<'a, Result<Transcript>> {
        Box::pin(async move {
            let running = self.running.as_ref().ok_or(Error::NotLoaded)?;
            self.request(running, audio, language).await
        })
    }

    fn uses_gpu(&self) -> bool {
        self.programs.gpu.is_some()
    }
}

/// Some models put a tag before the transcript (Qwen3-ASR writes
/// `language English<asr_text>...`). Only what the model added is removed.
fn strip_wrapping(text: &str) -> String {
    let text = text.rsplit_once("<asr_text>").map_or(text, |(_, after)| after);
    text.trim().trim_end_matches("</asr_text>").trim().to_string()
}

/// A port nothing is listening on. Another program could take it before the
/// server does; the server then fails to start and the load is reported failed.
fn free_port() -> Result<u16> {
    let io = |e| Error::io(Path::new("127.0.0.1"), e);
    Ok(TcpListener::bind(("127.0.0.1", 0)).map_err(io)?.local_addr().map_err(io)?.port())
}

fn random_key() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|e| Error::Engine(format!("no random numbers: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Mono 16-bit PCM WAV.
fn wav_bytes(audio: &Audio) -> Vec<u8> {
    let data = (audio.samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&audio.sample_rate.to_le_bytes());
    out.extend_from_slice(&(audio.sample_rate.saturating_mul(2)).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // bytes per frame
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in &audio.samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_tags_are_removed_and_words_are_kept() {
        assert_eq!(strip_wrapping("language English<asr_text>Hello there."), "Hello there.");
        assert_eq!(strip_wrapping("  language of love "), "language of love");
    }

    #[test]
    fn the_wav_reads_back() {
        let audio = Audio { sample_rate: 16_000, samples: vec![0.0, 0.5, -1.0] };
        let back = Audio::from_wav_bytes(&wav_bytes(&audio)).unwrap();
        assert_eq!(back.sample_rate, 16_000);
        assert_eq!(back.samples.len(), 3);
    }
}
