// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Runs the selected model for the app.
//!
//! A backend is started the first time it's needed and kept for later
//! dictations. This reloads when the model changes, retries once after a crash
//! or hang, moves from GPU to CPU if the GPU is at fault, and drops the backend
//! after a quiet spell so the model's memory goes back to the computer.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::backend::{Backend, Backends, Hardware, InstalledModel};
use crate::chunk::{has_signal, split_at_quiet_points};
use crate::error::{Error, Result};
use crate::transcriber::{Audio, Transcript};

#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Drop the backend after this long without a dictation. Zero never.
    pub idle_unload: Duration,
    /// Loading a large model can take a while on a slow disk.
    pub load_timeout: Duration,
    /// Time allowed for a transcription: this plus `per_audio_second` for
    /// every second of audio.
    pub transcribe_base_timeout: Duration,
    pub per_audio_second: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        SessionConfig {
            idle_unload: Duration::from_secs(300),
            load_timeout: Duration::from_secs(180),
            transcribe_base_timeout: Duration::from_secs(60),
            per_audio_second: Duration::from_secs(4),
        }
    }
}

struct Loaded {
    backend: Box<dyn Backend>,
    model: InstalledModel,
    hardware: Hardware,
    last_used: Instant,
}

pub struct Session {
    backends: Arc<dyn Backends>,
    cfg: SessionConfig,
    /// Held apart from `cfg` so a settings change applies at once.
    idle_ms: AtomicU64,
    use_gpu: AtomicBool,
    beam: AtomicU8,
    low_memory: AtomicBool,
    gpu_failed: std::sync::Mutex<std::collections::HashSet<String>>,
    state: Mutex<Option<Loaded>>,
}

impl Session {
    pub fn new(backends: Arc<dyn Backends>, cfg: SessionConfig) -> Arc<Self> {
        let idle_ms = AtomicU64::new(cfg.idle_unload.as_millis() as u64);
        Arc::new(Session {
            backends,
            cfg,
            idle_ms,
            use_gpu: AtomicBool::new(true),
            beam: AtomicU8::new(0),
            low_memory: AtomicBool::new(false),
            gpu_failed: Default::default(),
            state: Mutex::new(None),
        })
    }

    /// Loads `model` if it isn't already loaded.
    pub async fn load(&self, model: &InstalledModel) -> Result<()> {
        let mut state = self.state.lock().await;
        self.ensure(&mut state, model).await
    }

    /// Transcribes with `model`, loading it first if needed. One dictation at a
    /// time: concurrent calls queue up.
    pub async fn transcribe(&self, model: &InstalledModel, audio: &Audio, language: Option<&str>) -> Result<Transcript> {
        self.decode_piece(model, audio, language, &[], true).await
    }

    pub async fn decode_piece(&self, model: &InstalledModel, audio: &Audio, language: Option<&str>, hotwords: &[String], finished: bool) -> Result<Transcript> {
        let mut state = self.state.lock().await;
        let result = match self.attempt(&mut state, model, audio, language, hotwords).await {
            Err(e) if is_backend_failure(&e) => {
                self.blame_gpu(&model.backend, state.as_ref().map(|l| l.hardware));
                *state = None;
                let retry = self.attempt(&mut state, model, audio, language, hotwords).await;
                if retry.as_ref().is_err_and(is_backend_failure) {
                    *state = None;
                }
                retry
            }
            other => other,
        };
        if finished && self.low_memory.load(Ordering::Relaxed) {
            *state = None;
        }
        result
    }

    pub async fn finish_stream(&self) {
        if self.low_memory.load(Ordering::Relaxed) {
            self.unload().await;
        }
    }

    pub fn set_beam(&self, width: u8) {
        self.beam.store(width, Ordering::Relaxed);
    }

    pub fn set_low_memory(&self, enabled: bool) {
        self.low_memory.store(enabled, Ordering::Relaxed);
    }

    pub fn wants_gpu(&self) -> bool {
        self.use_gpu.load(Ordering::Relaxed)
    }

    async fn ensure(&self, state: &mut Option<Loaded>, model: &InstalledModel) -> Result<()> {
        if state.as_ref().is_some_and(|l| &l.model == model && l.hardware == self.hardware(&model.backend, l.backend.as_ref())) {
            return Ok(());
        }
        // Free the old model first so two are never in memory at once.
        *state = None;
        let mut rollback = None;
        loop {
            let fallback = rollback.is_some();
            let mut backend = match rollback.take() {
                Some(previous) => previous,
                None => self.backends.create(&model.backend)?,
            };
            let hardware = if fallback { Hardware::Cpu } else { self.hardware(&model.backend, backend.as_ref()) };
            let loading = tokio::time::timeout(self.cfg.load_timeout, backend.load(model, hardware)).await;
            let result = loading
                .unwrap_or_else(|_| Err(Error::Timeout(format!("loading {} took too long", model.id))));
            match result {
                Ok(()) => {
                    if let Some(path) = backend.program(hardware) {
                        self.backends.remember(model, &path);
                    }
                    *state = Some(Loaded { backend, model: model.clone(), hardware, last_used: Instant::now() });
                    return Ok(());
                }
                Err(_) if hardware == Hardware::Gpu => {
                    self.blame_gpu(&model.backend, Some(hardware));
                }
                Err(e) if !fallback => {
                    rollback = backend.program(hardware).and_then(|path| self.backends.previous(model, &path));
                    if rollback.is_none() { return Err(e); }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn attempt(
        &self,
        state: &mut Option<Loaded>,
        model: &InstalledModel,
        audio: &Audio,
        language: Option<&str>,
        hotwords: &[String],
    ) -> Result<Transcript> {
        if !has_signal(&audio.samples, audio.sample_rate) {
            return Ok(Transcript { text: String::new(), language: None });
        }
        self.ensure(state, model).await?;
        let loaded = state.as_mut().ok_or(Error::NotLoaded)?;

        let width = self.beam.load(Ordering::Relaxed);
        let beam = (width > 0 && supports_beam(&model.backend, &model.model_type)).then_some(width);
        let mut parts: Vec<String> = Vec::new();
        let mut detected = None;
        for piece in split_at_quiet_points(&audio.samples, audio.sample_rate, model.max_chunk_seconds) {
            if piece.len() != audio.samples.len() && !has_signal(piece, audio.sample_rate) {
                continue;
            }
            let owned;
            let piece = if piece.len() == audio.samples.len() {
                audio
            } else {
                owned = Audio { sample_rate: audio.sample_rate, samples: piece.to_vec() };
                &owned
            };
            let allowed = self.cfg.transcribe_base_timeout
                + self.cfg.per_audio_second.mul_f64(piece.duration_ms() as f64 / 1000.0);
            let transcript = tokio::time::timeout(allowed, loaded.backend.transcribe(piece, language, hotwords, beam))
                .await
                .map_err(|_| Error::Timeout(format!("transcribing took longer than {} s", allowed.as_secs())))??;
            detected = detected.or(transcript.language);
            parts.push(transcript.text);
            loaded.last_used = Instant::now();
        }
        loaded.last_used = Instant::now();
        Ok(Transcript { text: clean_output(&parts.join(" ")), language: detected })
    }

    fn hardware(&self, name: &str, backend: &dyn Backend) -> Hardware {
        let gpu = backend.uses_gpu()
            && self.use_gpu.load(Ordering::Relaxed)
            && !self.gpu_failed.lock().unwrap_or_else(|e| e.into_inner()).contains(name);
        if gpu { Hardware::Gpu } else { Hardware::Cpu }
    }

    fn blame_gpu(&self, name: &str, hardware: Option<Hardware>) {
        if hardware == Some(Hardware::Gpu) {
            self.gpu_failed.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_owned());
        }
    }

    /// Drops the backend, returning all its memory.
    pub async fn unload(&self) {
        *self.state.lock().await = None;
    }

    pub async fn loaded_model(&self) -> Option<String> {
        self.state.lock().await.as_ref().map(|l| l.model.id.clone())
    }

    /// Zero keeps the model loaded.
    pub fn set_idle_unload(&self, idle: Duration) {
        self.idle_ms.store(idle.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn set_use_gpu(&self, use_gpu: bool) {
        self.use_gpu.store(use_gpu, Ordering::Relaxed);
        if use_gpu {
            self.gpu_failed.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }

    /// Background task that unloads after the idle time of quiet.
    pub fn spawn_idle_reaper(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let this = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let Some(session) = this.upgrade() else { return };
                let idle = Duration::from_millis(session.idle_ms.load(Ordering::Relaxed));
                if idle.is_zero() {
                    continue;
                }
                // Never queue behind a dictation in progress.
                let Ok(mut state) = session.state.try_lock() else { continue };
                if state.as_ref().is_some_and(|l| l.last_used.elapsed() >= idle) {
                    *state = None;
                }
            }
        })
    }
}

pub(crate) fn supports_beam(backend: &str, kind: &str) -> bool {
    backend == "sherpa" && matches!(kind, "transducer" | "zipformer_transducer")
}

fn is_backend_failure(e: &Error) -> bool {
    matches!(e, Error::WorkerGone(_) | Error::Timeout(_))
}

pub use crate::text::clean_output;
