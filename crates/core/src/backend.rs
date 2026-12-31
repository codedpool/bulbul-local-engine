// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! What every speech backend provides. The [`Session`](crate::session::Session)
//! owns everything else: chunking, timeouts, retries, idle unload and the
//! fall back from GPU to CPU.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use crate::error::{Error, Result};
use crate::transcriber::{Audio, Transcript};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hardware {
    Gpu,
    Cpu,
}

/// An installed model, ready to hand to a backend.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledModel {
    pub id: String,
    pub backend: String,
    pub model_type: String,
    /// Role (`model`, `encoder`, `tokens`, ...) to absolute path.
    pub paths: BTreeMap<String, PathBuf>,
    /// CPU threads; `None` lets the backend decide.
    pub num_threads: Option<u32>,
    /// Longest piece of audio the model should be given at once.
    pub max_chunk_seconds: f32,
}

impl InstalledModel {
    pub fn path(&self, role: &str) -> Result<&PathBuf> {
        self.paths
            .get(role)
            .ok_or_else(|| Error::Engine(format!("{} has no \"{role}\" file", self.id)))
    }
}

/// One running backend holding at most one model. Dropping it ends its
/// process and frees the model's memory.
pub trait Backend: Send {
    fn program(&self, _hw: Hardware) -> Option<PathBuf> { None }

    fn load<'a>(&'a mut self, model: &'a InstalledModel, hw: Hardware) -> BoxFuture<'a, Result<()>>;

    /// `audio` is mono and already no longer than the model's maximum.
    fn transcribe<'a>(&'a mut self, audio: &'a Audio, language: Option<&'a str>, hotwords: &'a [String], beam: Option<u8>) -> BoxFuture<'a, Result<Transcript>>;

    /// Whether this backend can use a GPU at all.
    fn uses_gpu(&self) -> bool {
        false
    }
}

/// Creates backends by name.
pub trait Backends: Send + Sync + 'static {
    /// Whether `backend` can run a model of `model_type` on this computer.
    fn supports(&self, backend: &str, model_type: &str) -> bool;

    fn create(&self, backend: &str) -> Result<Box<dyn Backend>>;

    fn remember(&self, _model: &InstalledModel, _program: &std::path::Path) {}
    fn previous(&self, _model: &InstalledModel, _failed: &std::path::Path) -> Option<Box<dyn Backend>> {
        None
    }
}
