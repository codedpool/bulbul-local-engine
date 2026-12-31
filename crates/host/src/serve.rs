// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Reads requests and answers them. Downloads run beside everything else, so
//! the menu and cancel stay responsive; model work (load, transcribe, unload,
//! delete) runs one at a time in the order it arrived.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bulbul_engine_core::custom_store::CustomModel;
use bulbul_engine_core::service::Service;
use bulbul_engine_core::{Audio, Error, Phase, Progress, ProgressFn};
use bulbul_engine_protocol::{decode_request, frame, ErrorKind, Request, Response, PROTOCOL_VERSION};
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

use crate::output::{Sender, Writer};

/// Work that touches the loaded model.
enum Job {
    Stream(Request, Vec<u8>),
    Load(String),
    Unload,
    Prune,
    Delete(String),
    Transcribe { sample_rate: u32, language: Option<String>, hotwords: Vec<String>, payload: Vec<u8>, _budget: OwnedSemaphorePermit },
}

/// Serves until the app closes the pipe or asks to shut down. Returns the
/// writer so the last replies can be flushed.
pub async fn run(data_dir: &Path) -> Result<Writer, Error> {
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let service = Service::open(data_dir, beside)?;
    let writer = Writer::start();
    let out = writer.sender();

    let (frames_tx, mut frames) = mpsc::channel::<(Vec<u8>, Vec<u8>)>(1);
    // A plain thread: a blocked read must not hold up shutting down.
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        loop {
            match frame::read(&mut input) {
                Ok(Some(f)) => {
                    if frames_tx.blocking_send(f).is_err() {
                        return;
                    }
                }
                Ok(None) => return,
                Err(e) => {
                    eprintln!("bulbul-engine: bad input: {e}");
                    return;
                }
            }
        }
    });

    let (jobs, job_queue) = mpsc::channel::<(u64, Job)>(8);
    tokio::spawn(run_jobs(service.clone(), out.clone(), job_queue));

    let budget = Arc::new(Semaphore::new(frame::MAX_PAYLOAD_BYTES));
    let background = Arc::new(Semaphore::new(8));
    let mut ready = false;
    while let Some((json, payload)) = frames.recv().await {
        let (seq, request) = match decode_request(&json) {
            Ok(r) => r,
            Err(e) => {
                out.error(0, ErrorKind::Other, format!("unreadable request: {e}"));
                continue;
            }
        };
        if !ready && !matches!(request, Request::Hello { .. } | Request::Shutdown) {
            out.error(seq, ErrorKind::Unsupported, "send hello before any work");
            continue;
        }
        let permit = if matches!(request, Request::Install { .. } | Request::Menu { refresh: true }) {
            let Ok(slot) = background.clone().try_acquire_owned() else {
                out.error(seq, ErrorKind::Busy, "too many background operations");
                continue;
            };
            Some(slot)
        } else {
            None
        };
        let queue = |job| {
            if jobs.try_send((seq, job)).is_err() {
                out.error(seq, ErrorKind::Busy, "model queue full");
            }
        };
        match request {
            Request::Hello { protocol } => {
                ready = protocol == PROTOCOL_VERSION;
                if !ready {
                    out.error(seq, ErrorKind::Unsupported, format!("expected protocol {PROTOCOL_VERSION}"));
                    continue;
                }
                out.send(
                    seq,
                    &Response::Ready { protocol: PROTOCOL_VERSION, engine_version: env!("CARGO_PKG_VERSION").into() },
                );
            }
            Request::Menu { refresh: false } => send_menu(&service, &out, seq),
            Request::Menu { refresh: true } => {
                let (service, out) = (service.clone(), out.clone());
                tokio::spawn(async move {
                    let _permit = permit;
                    // Offline still gets the menu in hand.
                    if let Err(e) = service.refresh().await {
                        eprintln!("bulbul-engine: menu refresh failed: {e}");
                    }
                    send_menu(&service, &out, seq);
                });
            }
            Request::Install { model_id } => {
                let out = out.clone();
                let install = service.install(&model_id, progress_to(out.clone(), seq));
                tokio::spawn(async move {
                    let _permit = permit;
                    out.finish(seq, install.await);
                });
            }
            Request::Cancel { model_id } => {
                service.cancel(&model_id);
                out.send(seq, &Response::Done);
            }
            Request::AddCustom { id, name, path, backend, model_type } => {
                let model = CustomModel {
                    id: id.unwrap_or_else(new_custom_id),
                    name,
                    backend,
                    model_type,
                    folder: path.into(),
                };
                out.finish(seq, service.add_custom(model));
            }
            Request::Settings { idle_unload_seconds, num_threads, use_gpu, low_memory, beam } => {
                if let Some(width) = beam {
                    if width > 8 {
                        out.error(seq, ErrorKind::Unsupported, "beam must be 0 through 8");
                        continue;
                    }
                    service.set_beam(width);
                }
                if let Some(enabled) = low_memory {
                    service.set_low_memory(enabled);
                }
                service.settings(idle_unload_seconds, num_threads, use_gpu);
                out.send(seq, &Response::Done);
            }
            Request::Load { model_id } => queue(Job::Load(model_id)),
            Request::Prune => queue(Job::Prune),
            Request::Unload => queue(Job::Unload),
            Request::Delete { model_id } => queue(Job::Delete(model_id)),
            Request::Transcribe { sample_rate, language, hotwords } => {
                match budget.clone().try_acquire_many_owned(payload.len() as u32) {
                    Ok(_budget) => queue(Job::Transcribe { sample_rate, language, hotwords, payload, _budget }),
                    Err(_) => out.error(seq, ErrorKind::Busy, "audio queue full"),
                }
            }
            Request::StreamAudio { .. } if payload.is_empty() || payload.len() > 64_000 => {
                out.error(seq, ErrorKind::Other, "send at most one second of 16 kHz PCM");
            }
            Request::StreamStart { .. } | Request::StreamCancel { .. } | Request::StreamFinish { .. }
                if !payload.is_empty() => out.error(seq, ErrorKind::Other, "unexpected audio"),
            Request::StreamStart { .. } | Request::StreamAudio { .. } |
            Request::StreamFinish { .. } | Request::StreamCancel { .. } => queue(Job::Stream(request, payload)),
            Request::Shutdown => {
                out.send(seq, &Response::Done);
                break;
            }
            Request::Unknown => out.error(seq, ErrorKind::Unsupported, "this engine doesn't know that request"),
        }
    }

    service.cancel_all();
    // Don't wait out a transcription nobody will read.
    let _ = tokio::time::timeout(Duration::from_secs(1), service.unload()).await;
    Ok(writer)
}

fn send_menu(service: &Service, out: &Sender, seq: u64) {
    match service.menu() {
        Ok(entries) => out.send(seq, &Response::Menu { entries }),
        Err(e) => out.failed(seq, &e),
    }
}

async fn run_jobs(service: Arc<Service>, out: Sender, mut queue: mpsc::Receiver<(u64, Job)>) {
    // What `Transcribe` uses: the model last asked for with `Load`.
    let mut current: Option<String> = None;
    let mut live = None;
    while let Some((seq, job)) = queue.recv().await {
        match job {
            Job::Stream(request, bytes) => {
                let Some(id) = current.as_deref() else {
                    out.failed(seq, &Error::NotLoaded);
                    continue;
                };
                match crate::live::handle(&mut live, &service, id, request, bytes).await {
                    Ok(reply) => out.send(seq, &reply),
                    Err(e) => out.failed(seq, &e),
                }
            }
            _ if live.is_some() => out.error(seq, ErrorKind::Busy, "finish or cancel the live session first"),
            Job::Load(id) => match service.load(&id).await {
                Ok(()) => {
                    current = Some(id);
                    out.send(seq, &Response::Loaded);
                }
                Err(e) => {
                    // Keep the previous selection for the next dictation.
                    out.failed(seq, &e);
                }
            },
            Job::Prune => out.finish(seq, service.prune().await),
            Job::Unload => {
                service.unload().await;
                current = None;
                out.send(seq, &Response::Done);
            }
            Job::Delete(id) => {
                let result = service.delete(&id).await;
                if result.is_ok() && current.as_deref() == Some(id.as_str()) {
                    current = None;
                }
                out.finish(seq, result);
            }
            Job::Transcribe { sample_rate, language, hotwords, payload, _budget } => {
                let audio = decode_audio(sample_rate, &payload);
                drop(payload);
                let result = match (&current, audio) {
                    (None, _) => Err(Error::NotLoaded),
                    (_, Err(e)) => Err(e),
                    (Some(id), Ok(audio)) => service.decode_piece(id, &audio, language.as_deref(), &hotwords, true).await,
                };
                match result {
                    Ok(t) => out.send(seq, &Response::Transcript { text: t.text, language: t.language }),
                    Err(e) => out.failed(seq, &e),
                }
            }
        }
    }
}

fn decode_audio(sample_rate: u32, payload: &[u8]) -> Result<Audio, Error> {
    if sample_rate == 0 {
        return Err(Error::BadAudio("no sample rate".into()));
    }
    Ok(Audio { sample_rate, samples: frame::bytes_to_samples(payload)? })
}

fn progress_to(out: Sender, seq: u64) -> ProgressFn {
    Arc::new(move |p: Progress| {
        let phase = match p.phase {
            Phase::Downloading => bulbul_engine_protocol::Phase::Downloading,
            Phase::Verifying => bulbul_engine_protocol::Phase::Verifying,
            Phase::Unpacking => bulbul_engine_protocol::Phase::Unpacking,
            Phase::Done => bulbul_engine_protocol::Phase::Done,
        };
        out.send(seq, &Response::Progress { phase, done: p.bytes_done, total: p.bytes_total });
    })
}

/// For an app that doesn't name its own.
fn new_custom_id() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("custom-{millis:x}")
}
