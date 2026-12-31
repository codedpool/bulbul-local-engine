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

// Where the signed files are published, and the key that signs them. The
// desktop release workflow sets both. Android pins the same source and key.
// Local desktop builds use only built-in copies by default.
#[cfg(target_os = "android")]
const BASE_URL: Option<&str> = Some("https://github.com/codedpool/bulbul-local-engine/releases/download/catalog");
#[cfg(target_os = "android")]
const PUBLIC_KEY: Option<&str> = Some(include_str!("../engine.pub"));
#[cfg(not(target_os = "android"))]
const BASE_URL: Option<&str> = option_env!("BULBUL_ENGINE_CATALOG_URL");
#[cfg(not(target_os = "android"))]
const PUBLIC_KEY: Option<&str> = option_env!("BULBUL_ENGINE_PUBLIC_KEY");

/// Far more than either file needs.
const MAX_BYTES: usize = 4 << 20;

/// Use the same signed catalog as desktop. Apply mobile policy even to cached copies.
pub async fn mobile_menu(installer: &Installer, cache: &Path, bundled: Menu, refresh: bool) -> Result<Menu> {
    let mut menu = newest(cache, bundled);
    if refresh {
        if let Ok(Some(updated)) = fetch_newer::<Menu>(installer, cache, menu.version).await {
            menu = updated;
        }
    }
    menu.models.retain(|m| m.platforms.iter().any(|p| p == "android")
        && m.runs_on("android", env!("CARGO_PKG_VERSION"))
        && matches!(m.backend.as_str(), "sherpa" | "whispercpp")
        && m.disk_bytes <= 100 * 1024 * 1024);
    Ok(menu)
}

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

/// Only trust bundled data and generations whose signatures still verify.
/// Also read the original two-file cache for existing installations.
pub fn generations<T: Document>(cache: &Path, bundled: T) -> Vec<T> {
    let mut docs = vec![bundled];
    if let Some(key) = PUBLIC_KEY {
        let mut dirs = vec![cache.to_owned()];
        if let Ok(entries) = fs::read_dir(cache.join(T::FILE).with_extension("versions")) {
            dirs.extend(entries.flatten().filter_map(|e| {
                e.file_name().to_str()?.parse::<u64>().ok()?;
                Some(e.path())
            }));
        }
        for dir in dirs {
            let Ok(json) = fs::read(dir.join(T::FILE)) else { continue };
            let Ok(sig) = fs::read_to_string(dir.join(format!("{}.sig", T::FILE))) else { continue };
            if let Ok(doc) = open_signed(&json, &sig, key) {
                docs.push(doc);
            }
        }
    }
    docs.sort_by_key(|d| std::cmp::Reverse(d.version()));
    docs
}

pub fn newest<T: Document>(cache: &Path, bundled: T) -> T {
    generations(cache, bundled).remove(0)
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
    let versions = cache.join(T::FILE).with_extension("versions");
    let staged = versions.join("pending");
    let dest = versions.join(doc.version().to_string());
    fs::create_dir_all(&staged).map_err(|e| Error::io(&staged, e))?;
    for (name, bytes) in [(T::FILE.to_string(), json.as_slice()), (format!("{}.sig", T::FILE), signature.as_bytes())] {
        let path = staged.join(name);
        fs::write(&path, bytes).map_err(|e| Error::io(&path, e))?;
    }
    // A failed write never replaces the working catalog.
    if dest.exists() {
        // Only a rejected generation can be newer than the active version.
        fs::remove_dir_all(&dest).map_err(|e| Error::io(&dest, e))?;
    }
    fs::rename(&staged, &dest).map_err(|e| Error::io(&dest, e))?;
    Ok(Some(doc))
}
