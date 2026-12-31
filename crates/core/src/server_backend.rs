// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Backends that are local HTTP servers: llama.cpp's `llama-server`,
//! whisper.cpp's `whisper-server` and our Python runner (`runner/server.py`).
//!
//! A server listens on 127.0.0.1 only, on a free port, behind a random secret
//! made for that one run: an API key for llama.cpp; for whisper.cpp, which has
//! none, a secret prefix on every path it serves.
//!
//! Flags and endpoints as of the pinned builds:
//! https://github.com/ggml-org/llama.cpp/blob/b13368/tools/server/README.md
//! https://github.com/ggml-org/whisper.cpp/blob/b5907/examples/server/server.cpp

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Child;

use crate::backend::{Backend, BoxFuture, Hardware, InstalledModel};
use crate::error::{Error, Result};
use crate::menu::is_safe_id;
use crate::python_env::installed_python;
use crate::process::{self, Tail};
use crate::transcriber::{Audio, Transcript};

const HEALTH_POLL: Duration = Duration::from_millis(200);
/// Room for the prompt, the audio and the transcript of one piece. Without a
/// limit the server sizes itself for the model's longest conversation.
const CONTEXT_TOKENS: &str = "8192";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Server {
    Llama,
    Whisper,
    Runner,
}

impl Server {
    fn name(self) -> &'static str {
        match self {
            Server::Llama => "llama.cpp",
            Server::Whisper => "whisper.cpp",
            Server::Runner => "the Python runner",
        }
    }
}

/// The builds of one server on this computer.
pub struct ServerPrograms {
    /// A CPU-only build.
    pub cpu: Option<PathBuf>,
    /// A Vulkan or Metal build.
    pub gpu: Option<PathBuf>,
    /// Where the server may keep files of its own.
    pub cache: PathBuf,
    /// The runner's folder (`server.py` and `adapters/`), when it is the runner.
    /// Its program is each adapter's own interpreter, not `cpu` or `gpu`.
    pub runner: Option<PathBuf>,
}

struct Running {
    child: Child,
    tail: Tail,
    /// Everything before the endpoint's own path.
    url: String,
    key: String,
}

pub struct ServerBackend {
    server: Server,
    programs: ServerPrograms,
    client: reqwest::Client,
    running: Option<Running>,
}

impl ServerBackend {
    pub fn new(server: Server, programs: ServerPrograms) -> Result<Self> {
        let client = reqwest::Client::builder()
            // A proxy setting must never send a loopback request elsewhere.
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| Error::Engine(format!("couldn't set up the local connection: {e}")))?;
        Ok(ServerBackend { server, programs, client, running: None })
    }

    /// The program and arguments for this hardware.
    fn command_line(
        &self,
        model: &InstalledModel,
        hw: Hardware,
        port: u16,
        key: &str,
    ) -> Result<(PathBuf, Vec<OsString>)> {
        if self.server == Server::Runner {
            return self.runner_command(model, hw, port);
        }
        let chosen = match hw {
            Hardware::Gpu => self.programs.gpu.as_ref(),
            Hardware::Cpu => self.programs.cpu.as_ref().or(self.programs.gpu.as_ref()),
        };
        let program = chosen.ok_or_else(|| Error::Unsupported(format!("{} isn't installed", self.server.name())))?.clone();

        let mut args: Vec<OsString> = Vec::new();
        let mut push = |a: &str, v: OsString| {
            args.push(a.into());
            args.push(v);
        };
        push("-m", model.path("model")?.into());
        push("--host", "127.0.0.1".into());
        push("--port", port.to_string().into());
        if let Some(n) = model.num_threads {
            push("-t", n.to_string().into());
        }
        match self.server {
            Server::Runner => {}
            Server::Llama => {
                push("--mmproj", model.path("mmproj")?.into());
                push("-c", CONTEXT_TOKENS.into());
                push("-np", "1".into());
                if hw == Hardware::Cpu {
                    push("--device", "none".into());
                    args.push("--no-mmproj-offload".into());
                }
                args.push("--offline".into());
                args.push("--no-ui".into());
            }
            Server::Whisper => {
                push("--request-path", format!("/{key}").into());
                if hw == Hardware::Cpu {
                    args.push("--no-gpu".into());
                }
                args.push("--no-timestamps".into());
            }
        }
        Ok((program, args))
    }

    /// `cache` is the runner's data folder, holding the environments.
    fn runner_command(&self, model: &InstalledModel, hw: Hardware, port: u16) -> Result<(PathBuf, Vec<OsString>)> {
        let missing = || Error::Unsupported("the Python runner isn't installed".into());
        let root = self.programs.runner.as_ref().ok_or_else(missing)?;
        if !is_safe_id(&model.model_type) {
            return Err(Error::Unsupported(format!("\"{}\" isn't an adapter", model.model_type)));
        }
        let adapter = root.join("adapters").join(&model.model_type);
        let python = installed_python(&self.programs.cache, &adapter).ok_or_else(missing)?;
        let folder = model.path("config")?.parent().ok_or_else(missing)?;
        // -I keeps the current directory and the user's packages out of reach.
        let args = vec![
            "-I".into(),
            root.join("server.py").into(),
            "--adapter".into(),
            adapter.into(),
            "--model".into(),
            folder.into(),
            "--device".into(),
            if hw == Hardware::Gpu { "mps" } else { "cpu" }.into(),
            "--port".into(),
            port.to_string().into(),
        ];
        Ok((python, args))
    }

    async fn start(&self, model: &InstalledModel, hw: Hardware) -> Result<Running> {
        let port = free_port()?;
        let key = random_key()?;
        let (program, args) = self.command_line(model, hw, port, &key)?;

        let mut cmd = process::command(&program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        if self.server == Server::Llama {
            // In the environment, not on the command line, where any user could read it.
            cmd.env("LLAMA_API_KEY", &key).env("LLAMA_CACHE", &self.programs.cache);
        }
        if cfg!(unix) {
            if let Some(dir) = program.parent() {
                cmd.env("LD_LIBRARY_PATH", dir);
            }
        }
        if self.server == Server::Runner {
            // Everything comes from the model folder; nothing is fetched.
            cmd.env("BULBUL_RUNNER_KEY", &key).env("HF_HUB_OFFLINE", "1").env("TRANSFORMERS_OFFLINE", "1");
            cmd.env("HF_HOME", &self.programs.cache);
            if let Some(n) = model.num_threads {
                cmd.env("OMP_NUM_THREADS", n.to_string());
            }
        }
        let (child, tail) = process::spawn(cmd, &program)?;
        let mut url = format!("http://127.0.0.1:{port}");
        if self.server == Server::Whisper {
            url = format!("{url}/{key}");
        }
        Ok(Running { child, tail, url, key })
    }

    /// Waits for the model to finish loading. The caller bounds the time.
    async fn until_healthy(&self, running: &mut Running) -> Result<()> {
        let health = format!("{}/health", running.url);
        loop {
            if let Ok(Some(status)) = running.child.try_wait() {
                let gone = Error::WorkerGone(format!("{} exited while loading ({status})", self.server.name()));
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
        let endpoint = match self.server {
            Server::Llama | Server::Runner => {
                if let Some(l) = language {
                    form = form.text("language", l.to_string());
                }
                "v1/audio/transcriptions"
            }
            Server::Whisper => {
                // Without a language it assumes English.
                form = form.text("language", language.unwrap_or("auto").to_string()).text("response_format", "json");
                "inference"
            }
        };
        let name = self.server.name();
        let response = self
            .client
            .post(format!("{}/{endpoint}", running.url))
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
                "{name} answered {}: {}",
                status.as_u16(),
                message.chars().take(300).collect::<String>()
            )));
        }
        let reply: serde_json::Value =
            serde_json::from_slice(&body).map_err(|e| Error::Engine(format!("{name} sent an unreadable reply: {e}")))?;
        let text = reply["text"].as_str().ok_or_else(|| Error::Engine(format!("{name} sent no text")))?;
        Ok(Transcript { text: strip_wrapping(text), language: language.map(str::to_string) })
    }
}

impl Backend for ServerBackend {
    fn program(&self, hw: Hardware) -> Option<PathBuf> {
        if let Some(root) = &self.programs.runner {
            return Some(root.join("server.py"));
        }
        match hw {
            Hardware::Gpu => self.programs.gpu.clone(),
            Hardware::Cpu => self.programs.cpu.clone().or_else(|| self.programs.gpu.clone()),
        }
    }

    fn load<'a>(&'a mut self, model: &'a InstalledModel, hw: Hardware) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.running = None;
            let mut running = self.start(model, hw).await?;
            self.until_healthy(&mut running).await?;
            self.running = Some(running);
            Ok(())
        })
    }

    fn transcribe<'a>(&'a mut self, audio: &'a Audio, language: Option<&'a str>, hotwords: &'a [String], _beam: Option<u8>) -> BoxFuture<'a, Result<Transcript>> {
        if !hotwords.is_empty() {
            return Box::pin(async { Err(Error::Unsupported("server does not support hotwords".into())) });
        }
        Box::pin(async move {
            let running = self.running.as_ref().ok_or(Error::NotLoaded)?;
            self.request(running, audio, language).await
        })
    }

    fn uses_gpu(&self) -> bool {
        if self.server == Server::Runner {
            // Apple's graphics is the only one the CPU build of torch can use.
            return cfg!(all(target_os = "macos", target_arch = "aarch64"));
        }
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
