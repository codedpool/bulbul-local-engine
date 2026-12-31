// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The Python environment of each runner adapter, made with uv: a pinned
//! interpreter and packages checked against their hashes.
//!
//! Options as of uv 0.14.0: https://docs.astral.sh/uv/reference/cli/

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::download::{CancelToken, Phase, Progress, ProgressFn};
use crate::error::{Error, Result};
use crate::process;

const MARKER: &str = ".complete";
const REQUIREMENTS: &str = "requirements.txt";
const PYTHON_VERSION: &str = "python-version";

// Maya uses the same pinned Transformers stack. Share its Python and Torch install.
fn dependencies(adapter: &Path) -> PathBuf {
    if adapter.file_name().is_some_and(|n| n == "maya_transcribe") {
        adapter.with_file_name("transformers")
    } else {
        adapter.to_owned()
    }
}

/// The folder for an adapter's environment. Its name follows from what goes
/// into it, so a changed adapter gets a fresh one.
fn env_dir(envs: &Path, adapter: &Path) -> Result<PathBuf> {
    let mut hash = Sha256::new();
    for file in [REQUIREMENTS, PYTHON_VERSION] {
        let path = adapter.join(file);
        hash.update(fs::read(&path).map_err(|e| Error::io(&path, e))?);
    }
    let name = adapter.file_name().and_then(|n| n.to_str()).unwrap_or("adapter");
    let digest: String = hash.finalize().iter().take(6).map(|b| format!("{b:02x}")).collect();
    Ok(envs.join("envs").join(format!("{name}-{digest}")))
}

fn python_in(env: &Path) -> PathBuf {
    if cfg!(windows) {
        env.join("Scripts").join("python.exe")
    } else {
        env.join("bin").join("python")
    }
}

/// The interpreter of a fully built environment.
pub fn installed_python(envs: &Path, adapter: &Path) -> Option<PathBuf> {
    let env = env_dir(envs, &dependencies(adapter)).ok()?;
    let python = python_in(&env);
    (env.join(MARKER).is_file() && python.is_file()).then_some(python)
}

/// Builds the adapter's environment unless it is already there.
pub async fn build(
    uv: &Path,
    envs: &Path,
    adapter: &Path,
    cancel: &CancelToken,
    on_progress: ProgressFn,
) -> Result<()> {
    if installed_python(envs, adapter).is_some() {
        return Ok(());
    }
    let adapter = dependencies(adapter);
    let env = env_dir(envs, &adapter)?;
    let version_file = adapter.join(PYTHON_VERSION);
    let version = fs::read_to_string(&version_file).map_err(|e| Error::io(&version_file, e))?;
    // uv doesn't report a total, so this only says that work is going on.
    on_progress(Progress { model_id: "runner".into(), phase: Phase::Unpacking, bytes_done: 0, bytes_total: 0 });

    let _ = fs::remove_dir_all(&env);
    let parent = env.parent().unwrap_or(envs);
    fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;

    run(uv, envs, cancel, &[
        "venv".as_ref(),
        "--managed-python".as_ref(),
        "--python".as_ref(),
        version.trim().as_ref(),
        env.as_os_str(),
    ])
    .await?;
    let python = python_in(&env);
    let requirements = adapter.join(REQUIREMENTS);
    run(uv, envs, cancel, &[
        "pip".as_ref(),
        "sync".as_ref(),
        "--require-hashes".as_ref(),
        "--torch-backend".as_ref(),
        "cpu".as_ref(),
        "--python".as_ref(),
        python.as_os_str(),
        requirements.as_os_str(),
    ])
    .await?;
    let marker = env.join(MARKER);
    fs::write(&marker, b"").map_err(|e| Error::io(&marker, e))
}

/// Runs uv with everything it keeps inside our data folder.
async fn run(uv: &Path, envs: &Path, cancel: &CancelToken, args: &[&std::ffi::OsStr]) -> Result<()> {
    let mut cmd = process::command(uv);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .env("UV_CACHE_DIR", envs.join("cache"))
        .env("UV_PYTHON_INSTALL_DIR", envs.join("python"))
        .env("UV_NO_CONFIG", "1")
        .env("UV_NO_PROGRESS", "1");
    if cfg!(unix) {
        cmd.env("HOME", envs);
    }
    let (mut child, tail) = process::spawn(cmd, uv)?;
    loop {
        if cancel.is_cancelled() {
            let _ = child.kill().await;
            return Err(Error::Cancelled);
        }
        match tokio::time::timeout(Duration::from_millis(200), child.wait()).await {
            Err(_) => continue,
            Ok(Ok(status)) if status.success() => return Ok(()),
            Ok(Ok(status)) => {
                let failed = Error::WorkerGone(format!("setting up Python failed ({status})"));
                return Err(tail.annotate(failed));
            }
            Ok(Err(e)) => return Err(Error::WorkerGone(format!("setting up Python failed: {e}"))),
        }
    }
}
