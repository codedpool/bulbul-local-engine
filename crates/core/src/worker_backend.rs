// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! A backend that is one of our own worker programs, spoken to over its
//! stdin/stdout with [`worker_protocol`](crate::worker_protocol).

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, ChildStdin, ChildStdout};

use crate::backend::{Backend, BoxFuture, Hardware, InstalledModel};
use crate::client::WorkerClient;
use crate::error::{Error, Result};
use crate::menu::ModelKind;
use crate::process::{self, Tail};
use crate::transcriber::{Audio, LoadSpec, Transcript};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);

struct Running {
    client: WorkerClient<ChildStdout, ChildStdin>,
    tail: Tail,
    // Dropping this ends the worker process.
    _child: Child,
}

pub struct WorkerBackend {
    program: PathBuf,
    running: Option<Running>,
}

impl WorkerBackend {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        WorkerBackend { program: program.into(), running: None }
    }

    async fn start(&self) -> Result<Running> {
        let mut cmd = process::command(&self.program);
        cmd.stdin(Stdio::piped());
        let (mut child, tail) = process::spawn(cmd, &self.program)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Error::WorkerGone("the speech backend's pipes weren't available".into()));
        };
        let client = tokio::time::timeout(HANDSHAKE_TIMEOUT, WorkerClient::handshake(stdout, stdin))
            .await
            .map_err(|_| Error::Timeout("the speech backend didn't answer its greeting".into()))?
            .map_err(|e| tail.annotate(e))?;
        Ok(Running { client, tail, _child: child })
    }
}

impl Backend for WorkerBackend {
    fn program(&self, _: Hardware) -> Option<PathBuf> { Some(self.program.clone()) }

    fn load<'a>(&'a mut self, model: &'a InstalledModel, _hw: Hardware) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let kind = ModelKind::parse(&model.model_type).ok_or_else(|| {
                Error::Engine(format!("this backend can't run {} models", model.model_type))
            })?;
            let spec = LoadSpec {
                model_id: model.id.clone(),
                kind,
                paths: model.paths.clone(),
                num_threads: model.num_threads,
            };
            let mut running = self.start().await?;
            running.client.load(&spec).await.map_err(|e| running.tail.annotate(e))?;
            self.running = Some(running);
            Ok(())
        })
    }

    fn transcribe<'a>(&'a mut self, audio: &'a Audio, language: Option<&'a str>, hotwords: &'a [String], beam: Option<u8>) -> BoxFuture<'a, Result<Transcript>> {
        Box::pin(async move {
            let running = self.running.as_mut().ok_or(Error::NotLoaded)?;
            running.client.transcribe(audio, language, hotwords, beam).await.map_err(|e| running.tail.annotate(e))
        })
    }
}
