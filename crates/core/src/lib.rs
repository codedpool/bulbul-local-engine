// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The heart of the Bulbul engine: which models exist ([`menu`]), where the
//! user's copies live ([`store`]), how they are downloaded, and how a backend
//! runs them ([`session`]). No speech engine is linked here: every backend is
//! a separate program.

#[cfg(feature = "client")]
pub mod backend;
pub mod chunk;
#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "download")]
pub mod components;
pub mod custom;
pub mod custom_store;
#[cfg(feature = "download")]
pub mod delivery;
#[cfg(feature = "download")]
pub mod download;
#[cfg(feature = "download")]
pub mod engine;
pub mod error;
pub mod menu;
#[cfg(feature = "client")]
pub mod process;
#[cfg(all(feature = "client", feature = "download"))]
pub mod python_env;
#[cfg(all(feature = "client", feature = "download"))]
pub mod server_backend;
#[cfg(all(feature = "client", feature = "download"))]
pub mod service;
#[cfg(feature = "client")]
pub mod session;
pub mod store;
pub mod testing;
#[cfg(all(test, feature = "download"))]
mod test_server;
pub mod text;
pub mod transcriber;
pub mod worker;
#[cfg(feature = "client")]
pub mod worker_backend;
pub mod worker_protocol;

#[cfg(feature = "download")]
pub use download::{CancelToken, Installer, Phase, Progress, ProgressFn};
pub use error::{Error, Result};
pub use menu::{ArchiveFormat, License, Menu, ModelEntry, ModelKind, RemoteFile, Source};
pub use store::{Status, Store};
pub use transcriber::{Audio, LoadSpec, TranscribeOptions, Transcriber, Transcript};
