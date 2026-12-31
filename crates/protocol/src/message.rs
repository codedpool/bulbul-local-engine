// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::frame::FrameError;

/// From the app to the engine. Each travels with a `seq` number that its
/// replies repeat, so several can be in progress at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Hello {
        protocol: u32,
    },
    Menu {
        #[serde(default)]
        refresh: bool,
    },
    Install {
        model_id: String,
    },
    Cancel {
        model_id: String,
    },
    Delete {
        model_id: String,
    },
    AddCustom {
        /// Reuses an id the app already saved; the engine makes one otherwise.
        #[serde(default)]
        id: Option<String>,
        name: String,
        path: String,
        backend: String,
        model_type: String,
    },
    /// The user's preferences. A field left out keeps its current value.
    Settings {
        /// Free a model's memory after this long unused; 0 never.
        #[serde(default)]
        idle_unload_seconds: Option<u64>,
        /// CPU threads; 0 lets the engine decide.
        #[serde(default)]
        num_threads: Option<u32>,
        #[serde(default)]
        use_gpu: Option<bool>,
        /// Release the backend after each dictation, retaining the selection.
        #[serde(default)]
        low_memory: Option<bool>,
        #[serde(default)]
        beam: Option<u8>,
    },
    Load {
        model_id: String,
    },
    Unload,
    Prune,
    /// The audio is the frame's payload.
    Transcribe {
        sample_rate: u32,
        #[serde(default)]
        hotwords: Vec<String>,
        #[serde(default)]
        language: Option<String>,
    },
    StreamStart { stream_id: u64, #[serde(default)] hotwords: Vec<String>, #[serde(default)] language: Option<String> },
    /// Up to one second of 16 kHz mono float32 PCM.
    StreamAudio { stream_id: u64 },
    StreamFinish { stream_id: u64 },
    StreamCancel { stream_id: u64 },
    Shutdown,
    #[serde(other)]
    Unknown,
}

/// From the engine to the app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ready {
        protocol: u32,
        engine_version: String,
    },
    Menu {
        entries: Vec<MenuEntry>,
    },
    Progress {
        phase: Phase,
        done: u64,
        total: u64,
    },
    Done,
    Loaded,
    Partial { stream_id: u64, stable: String, preview: String },
    Transcript {
        text: String,
        #[serde(default)]
        language: Option<String>,
    },
    Error {
        kind: ErrorKind,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        needed_bytes: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        available_bytes: Option<u64>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Downloading,
    Verifying,
    Unpacking,
    Done,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Busy,
    Cancelled,
    NoSpace,
    Network,
    Corrupt,
    Unsupported,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    DependenciesMissing,
    RepairRequired,
    NotInstalled,
    Incomplete,
    Installed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Licence {
    pub spdx: String,
    pub author: String,
    pub url: String,
    /// The credit line to show next to the model, when the licence needs one.
    #[serde(default)]
    pub attribution: Option<String>,
    /// The downloaded files are a conversion of the original.
    #[serde(default)]
    pub converted: bool,
}

/// One model as the app shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuEntry {
    pub id: String,
    pub name: String,
    /// What the maker says about the model.
    #[serde(default)]
    pub claims: String,
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub multilingual: bool,
    #[serde(default)]
    pub supports_hotwords: bool,
    #[serde(default)]
    pub supports_beam: bool,
    #[serde(default)]
    pub experimental: bool,
    #[serde(default)]
    pub licence: Option<Licence>,
    #[serde(default)]
    pub download_bytes: u64,
    #[serde(default)]
    pub disk_bytes: u64,
    #[serde(default)]
    pub memory_mb: Option<u64>,
    /// Rounded unpacked model size as a resident-weight estimate, excluding runtime overhead.
    #[serde(default)]
    pub estimated_weight_mib: Option<u64>,
    pub status: ModelStatus,
    /// Downloaded and checksum-checked by the engine.
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub partial_bytes: u64,
    #[serde(default)]
    pub downloading: bool,
    /// Added by the user, not from the menu.
    #[serde(default)]
    pub custom: bool,
}

fn with_seq<T: Serialize>(seq: u64, message: &T) -> Result<Vec<u8>, FrameError> {
    let mut value = serde_json::to_value(message)?;
    if let Value::Object(map) = &mut value {
        map.insert("seq".into(), seq.into());
    }
    Ok(serde_json::to_vec(&value)?)
}

fn split_seq<T: for<'de> Deserialize<'de>>(json: &[u8]) -> Result<(u64, T), FrameError> {
    let value: Value = serde_json::from_slice(json)?;
    let seq = value.get("seq").and_then(Value::as_u64).unwrap_or(0);
    Ok((seq, serde_json::from_value(value)?))
}

/// The JSON part of a request frame.
pub fn encode_request(seq: u64, request: &Request) -> Result<Vec<u8>, FrameError> {
    with_seq(seq, request)
}

pub fn decode_request(json: &[u8]) -> Result<(u64, Request), FrameError> {
    split_seq(json)
}

pub fn encode_response(seq: u64, response: &Response) -> Result<Vec<u8>, FrameError> {
    with_seq(seq, response)
}

pub fn decode_response(json: &[u8]) -> Result<(u64, Response), FrameError> {
    split_seq(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_is_optional_for_batch_and_live_requests() {
        let (_, batch) = decode_request(br#"{"type":"transcribe","sample_rate":16000}"#).unwrap();
        assert!(matches!(batch, Request::Transcribe { hotwords, .. } if hotwords.is_empty()));
        let (_, live) = decode_request(br#"{"type":"stream_start","stream_id":1,"hotwords":["Phoebe"]}"#).unwrap();
        assert!(matches!(live, Request::StreamStart { hotwords, .. } if hotwords == ["Phoebe"]));
    }

    #[test]
    fn requests_carry_their_sequence_number() {
        let json = encode_request(7, &Request::Load { model_id: "m".into() }).unwrap();
        assert_eq!(decode_request(&json).unwrap(), (7, Request::Load { model_id: "m".into() }));
    }

    #[test]
    fn newer_messages_and_fields_do_not_break_older_readers() {
        let (seq, r) = decode_request(br#"{"type":"something_new","seq":3,"extra":1}"#).unwrap();
        assert_eq!((seq, r), (3, Request::Unknown));
        let (_, r) = decode_response(br#"{"type":"loaded","seq":1,"extra":true}"#).unwrap();
        assert_eq!(r, Response::Loaded);
        let (_, r) = decode_response(br#"{"type":"error","seq":1,"kind":"brand_new","message":"x"}"#).unwrap();
        assert!(matches!(r, Response::Error { kind: ErrorKind::Other, .. }));
    }
}
