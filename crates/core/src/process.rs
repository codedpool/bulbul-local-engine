// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Starting backend programs: a minimal environment, no console window, stderr
//! kept for crash reports, and the child killed when its handle is dropped.

use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::error::{Error, Result};

/// The last few lines a backend wrote to stderr.
#[derive(Debug, Clone, Default)]
pub struct Tail(Arc<Mutex<VecDeque<String>>>);

const TAIL_LINES: usize = 12;

impl Tail {
    pub fn push(&self, line: String) {
        if let Ok(mut t) = self.0.lock() {
            if t.len() == TAIL_LINES {
                t.pop_front();
            }
            t.push_back(line);
        }
    }

    /// Adds the backend's last words to a "stopped unexpectedly" error.
    pub fn annotate(&self, e: Error) -> Error {
        let lines: Vec<String> = self.0.lock().map(|t| t.iter().cloned().collect()).unwrap_or_default();
        match e {
            Error::WorkerGone(m) if !lines.is_empty() => {
                Error::WorkerGone(format!("{m} (last output: {})", lines.join(" | ")))
            }
            other => other,
        }
    }
}

/// Only these variables reach a backend. In particular, nothing else from the
/// parent's environment (API keys and the like) does.
pub fn minimal_env(vars: impl Iterator<Item = (String, String)>) -> Vec<(String, String)> {
    const ALLOWED: &[&str] =
        &["SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR", "LANG", "LC_ALL"];
    vars.filter(|(k, _)| ALLOWED.iter().any(|a| a.eq_ignore_ascii_case(k))).collect()
}

/// A command for `program` with the clean environment and piped output. The
/// caller sets arguments and stdin.
pub fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for (k, v) in minimal_env(std::env::vars()) {
        cmd.env(k, v);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flash
    cmd
}

/// Spawns `cmd` and keeps draining its stderr: a full pipe would freeze it.
pub fn spawn(mut cmd: Command, program: &Path) -> Result<(Child, Tail)> {
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::WorkerGone(format!("couldn't start {}: {e}", program.display())))?;
    let tail = Tail::default();
    if let Some(stderr) = child.stderr.take() {
        let sink = tail.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                sink.push(line);
            }
        });
    }
    Ok((child, tail))
}
