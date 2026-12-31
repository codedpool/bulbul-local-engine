// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Messages between the Bulbul app and the engine (protocol 2).
//!
//! The app knows model ids only, never model types or file paths, so new kinds
//! of model never need an app change.
//!
//! Compatibility rules, which keep the protocol number stable: unknown fields
//! are ignored, unknown message types decode to `Unknown`, and new features are
//! added as optional fields or new messages.

pub mod frame;
mod message;

pub use message::{
    decode_request, decode_response, encode_request, encode_response, ErrorKind, Licence, MenuEntry,
    ModelStatus, Phase, Request, Response,
};

/// Bump only when the compatibility rules above can't hold.
pub const PROTOCOL_VERSION: u32 = 2;
