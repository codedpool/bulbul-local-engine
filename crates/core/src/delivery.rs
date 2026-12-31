// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! How the menu and the component list are updated without a new engine.
//!
//! A newer copy is fetched with its signature, checked against the key built
//! into the engine, and cached. A copy is only taken if its version is higher
//! than the one in hand, so an old signed file can't be replayed. The copy
//! built into the engine covers first run and offline use.

use std::fs;
use std::path::Path;

use crate::components::Components;
use crate::download::Installer;
use crate::engine::verify_manifest;
use crate::error::{Error, Result};
use crate::menu::Menu;

/// Where the signed files are published, and the key that signs them. The
/// release workflow sets both when it builds the engine; a local build has
/// neither and uses only the built-in copies.
const BASE_URL: Option<&str> = option_env!("BULBUL_ENGINE_CATALOG_URL");
const PUBLIC_KEY: Option<&str> = option_env!("BULBUL_ENGINE_PUBLIC_KEY");

/// Far more than either file needs.
const MAX_BYTES: usize = 4 << 20;

pub trait Document: Sized {
    /// File name both where it's published and in the cache.
    const FILE: &'static str;
    fn parse(json: &str) -> Result<Self>;
    fn version(&self) -> u64;
}

impl Document for Menu {
    const FILE: &'static str = "menu.json";
    fn parse(json: &str) -> Result<Self> {
        Menu::from_json(json)
    }
    fn version(&self) -> u64 {
        self.version
    }
}

impl Document for Components {
    const FILE: &'static str = "components.json";
    fn parse(json: &str) -> Result<Self> {
        Components::from_json(json)
    }
    fn version(&self) -> u64 {
        self.version
    }
}

fn open_signed<T: Document>(json: &[u8], signature: &str, key: &str) -> Result<T> {
    verify_manifest(json, signature, key)?;
    let text = std::str::from_utf8(json).map_err(|_| Error::InvalidMenu(format!("{} isn't text", T::FILE)))?;
    T::parse(text)
}

/// The cached copy if it is intact and newer than `bundled`, else `bundled`.
pub fn newest<T: Document>(cache: &Path, bundled: T) -> T {
    let Some(key) = PUBLIC_KEY else { return bundled };
    let read = || -> Option<T> {
        let json = fs::read(cache.join(T::FILE)).ok()?;
        let signature = fs::read_to_string(cache.join(format!("{}.sig", T::FILE))).ok()?;
        open_signed(&json, &signature, key).ok()
    };
    match read() {
        Some(cached) if cached.version() > bundled.version() => cached,
        _ => bundled,
    }
}

/// Fetches the published copy. `Ok(None)` when it isn't newer than `have`, or
/// nothing is published yet.
pub async fn fetch_newer<T: Document>(installer: &Installer, cache: &Path, have: u64) -> Result<Option<T>> {
    let (Some(base), Some(key)) = (BASE_URL, PUBLIC_KEY) else { return Ok(None) };
    let url = format!("{base}/{}", T::FILE);
    let json = installer.fetch_small(&url, MAX_BYTES).await?;
    let signature = installer.fetch_small(&format!("{url}.sig"), MAX_BYTES).await?;
    let signature = String::from_utf8(signature)
        .map_err(|_| Error::InvalidMenu(format!("the signature of {} isn't text", T::FILE)))?;
    let doc: T = open_signed(&json, &signature, key)?;
    if doc.version() <= have {
        return Ok(None);
    }
    fs::create_dir_all(cache).map_err(|e| Error::io(cache, e))?;
    for (name, bytes) in [(T::FILE.to_string(), json.as_slice()), (format!("{}.sig", T::FILE), signature.as_bytes())] {
        let path = cache.join(name);
        fs::write(&path, bytes).map_err(|e| Error::io(&path, e))?;
    }
    Ok(Some(doc))
}
