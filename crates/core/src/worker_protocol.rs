// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The conversation between the engine and a worker program of its own
//! (sherpa-onnx). Not the app protocol: that is `bulbul-engine-protocol`.
//!
//! Messages travel over the worker's stdin/stdout as *frames*:
//!
//! ```text
//! [u32 json_len, little endian][u32 payload_len, little endian][json][payload]
//! ```
//!
//! The JSON is a [`Request`] or [`Response`]. The optional payload carries
//! audio as raw little-endian `f32` samples, which is far more compact and
//! faster than writing every sample as JSON text.
//!
//! Frame sizes are capped on both sides, so a corrupted or hostile stream
//! can't make either program allocate unbounded memory.

use std::collections::BTreeMap;
use std::io::{Read, Write};

pub use bulbul_engine_protocol::frame::{parse_header, samples_to_bytes};

use bulbul_engine_protocol::frame;
use serde::{Deserialize, Serialize};

use crate::menu::ModelKind;
use crate::error::{Error, Result};

/// Bump when a change to the messages isn't backward compatible. The app
/// refuses a worker that speaks a different version and asks for a re-download.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// First message: states the version the app speaks.
    Hello { protocol: u32 },
    /// Load a model. Paths are absolute and point into the model store.
    Load {
        model_id: String,
        kind: ModelKind,
        paths: BTreeMap<String, String>,
        num_threads: Option<u32>,
    },
    /// Transcribe the audio in the frame's payload (f32 LE samples).
    Transcribe { #[serde(default)] beam: Option<u8>, #[serde(default)] hotwords: Vec<String>, id: u64, sample_rate: u32, language: Option<String> },
    /// Free the loaded model's memory.
    Unload,
    /// Exit cleanly.
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    /// Answer to `Hello`: the worker's version and the engine it wraps.
    Ready { #[serde(default)] beam: bool, #[serde(default)] hotwords: bool, protocol: u32, engine: String },
    Loaded { model_id: String },
    Transcript { id: u64, text: String, language: Option<String> },
    Unloaded,
    /// A request failed. The worker keeps running unless the failure is fatal.
    Error { id: Option<u64>, message: String },
}

/// Encodes one frame.
pub fn encode_frame<T: Serialize>(msg: &T, payload: &[u8]) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(msg).map_err(|e| Error::Engine(format!("encoding a message: {e}")))?;
    Ok(frame::encode(&json, payload)?)
}

pub fn decode_json<T: for<'de> Deserialize<'de>>(json: &[u8]) -> Result<T> {
    serde_json::from_slice(json).map_err(|e| Error::Engine(format!("an unreadable message: {e}")))
}

pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T, payload: &[u8]) -> Result<()> {
    let json = serde_json::to_vec(msg).map_err(|e| Error::Engine(format!("encoding a message: {e}")))?;
    Ok(frame::write(w, &json, payload)?)
}

/// Reads one frame. `Ok(None)` means the stream ended cleanly between frames.
pub fn read_frame<R: Read>(r: &mut R) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    Ok(frame::read(r)?)
}

pub fn bytes_to_samples(bytes: &[u8]) -> Result<Vec<f32>> {
    frame::bytes_to_samples(bytes).map_err(|e| Error::BadAudio(e.to_string()))
}
