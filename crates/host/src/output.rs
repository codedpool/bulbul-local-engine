// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The only thing allowed to write to stdout: one thread, so replies from
//! concurrent requests never interleave.

use std::io::Write;
use std::sync::mpsc;
use std::thread::JoinHandle;

use bulbul_engine_core::Error;
use bulbul_engine_protocol::{encode_response, frame, ErrorKind, Response};

enum Item {
    Frame(Vec<u8>),
    Close,
}

#[derive(Clone)]
pub struct Sender(mpsc::SyncSender<Item>);

pub struct Writer {
    sender: Sender,
    thread: JoinHandle<()>,
}

impl Writer {
    pub fn start() -> Writer {
        let (tx, rx) = mpsc::sync_channel::<Item>(64);
        let thread = std::thread::spawn(move || {
            let mut out = std::io::stdout().lock();
            while let Ok(Item::Frame(bytes)) = rx.recv() {
                if out.write_all(&bytes).and_then(|_| out.flush()).is_err() {
                    break;
                }
            }
        });
        Writer { sender: Sender(tx), thread }
    }

    pub fn sender(&self) -> Sender {
        self.sender.clone()
    }

    /// Writes what is queued, then stops.
    pub fn close(self) {
        let _ = self.sender.0.send(Item::Close);
        let _ = self.thread.join();
    }
}

impl Sender {
    pub fn send(&self, seq: u64, response: &Response) {
        let framed = encode_response(seq, response).and_then(|json| frame::encode(&json, &[]));
        match framed {
            Ok(bytes) => {
                let _ = self.0.send(Item::Frame(bytes));
            }
            Err(e) => eprintln!("bulbul-engine: couldn't encode a reply: {e}"),
        }
    }

    pub fn error(&self, seq: u64, kind: ErrorKind, message: impl Into<String>) {
        self.send(seq, &Response::Error { kind, message: message.into(), needed_bytes: None, available_bytes: None });
    }

    /// `Done` or the error.
    pub fn finish(&self, seq: u64, result: Result<(), Error>) {
        match result {
            Ok(()) => self.send(seq, &Response::Done),
            Err(e) => self.failed(seq, &e),
        }
    }

    pub fn failed(&self, seq: u64, e: &Error) {
        let (kind, needed_bytes, available_bytes) = match e {
            Error::Cancelled => (ErrorKind::Cancelled, None, None),
            Error::NotEnoughSpace { needed, available } => (ErrorKind::NoSpace, Some(*needed), Some(*available)),
            Error::Network { .. } => (ErrorKind::Network, None, None),
            Error::HashMismatch { .. } | Error::Archive(_) => (ErrorKind::Corrupt, None, None),
            Error::Unsupported(_) => (ErrorKind::Unsupported, None, None),
            _ => (ErrorKind::Other, None, None),
        };
        self.send(seq, &Response::Error { kind, message: e.to_string(), needed_bytes, available_bytes });
    }
}
