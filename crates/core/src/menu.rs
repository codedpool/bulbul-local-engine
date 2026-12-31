// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The model menu: every model the engine offers, which backend runs it,
//! where to download it from and how to check what arrived.
//!
//! `menu.json` is *generated*, never edited by hand: sizes and hashes come
//! from the real files. [`Menu::validate`] enforces the rules relied on here.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Menu format version this code understands.
pub const SCHEMA: u32 = 1;

/// The menu built into the engine, for first run and offline use.
const BUNDLED: &str = include_str!("../menu.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Menu {
    pub schema: u32,
    /// Only ever goes up; an older menu than the cached one is refused.
    pub version: u64,
    /// Date the generator ran, `YYYY-MM-DD`. Informational.
    pub generated: String,
    pub models: Vec<ModelEntry>,
}

/// The model types the sherpa-onnx backend knows how to load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Whisper,
    /// Encoder / decoder / joiner (Parakeet and friends).
    Transducer,
    /// SraVaani 1.5, a NeMo TDT model with 128 mel features.
    SraVaani,
    NemoCtc,
    Moonshine,
    Qwen3Asr,
    OmnilingualCtc,
    Paraformer,
    SenseVoice,
    FunasrNano,
    FireRedAsr,
    FireRedAsrCtc,
    Dolphin,
    Canary,
    CohereTranscribe,
    MedasrCtc,
    ZipformerCtc,
    WenetCtc,
    Tdnn,
    TelespeechCtc,
    W2vBertCtc,
    /// Encoder / decoder / joiner that isn't a NeMo model.
    ZipformerTransducer,
    /// Telegram TinyASR offline Zipformer and Zapformer exports.
    TinyAsr,
}

impl ModelKind {
    /// From the snake_case name used in the menu and in custom models.
    pub fn parse(name: &str) -> Option<ModelKind> {
        serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    /// What the maker says about the model.
    pub claims: String,
    /// Which backend runs it, e.g. `sherpa`, `llamacpp`.
    pub backend: String,
    /// The model type, as that backend names it. A string so an older engine
    /// can read a menu that has types it doesn't know.
    #[serde(rename = "type")]
    pub model_type: String,
    /// Language tags, including three-letter codes and script variants. Empty with `multilingual`
    /// set means "many languages; see the model's own docs".
    pub languages: Vec<String>,
    pub multilingual: bool,
    pub experimental: bool,
    pub license: License,
    pub source: Source,
    /// Role (`encoder`, `decoder`, `joiner`, `tokens`, `model`, ...) to the
    /// file's path inside the model folder once installed.
    pub layout: BTreeMap<String, String>,
    /// Memory needed to run it, when known.
    #[serde(default)]
    pub memory_mb: Option<u64>,
    /// Longest stretch of audio to hand the model at once.
    #[serde(default)]
    pub max_chunk_seconds: Option<f32>,
    /// `windows`, `macos`, `linux`, `android`. Empty means all of them.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Hidden from engines older than this.
    #[serde(default)]
    pub min_engine: Option<String>,
    /// Bytes to download.
    pub download_bytes: u64,
    /// Bytes on disk once installed.
    pub disk_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct License {
    /// SPDX identifier, e.g. `Apache-2.0`.
    pub spdx: String,
    /// Who made the original model.
    pub author: String,
    pub url: String,
    /// The credit line to show next to the model, when the licence requires
    /// one (CC-BY). `None` otherwise.
    pub attribution: Option<String>,
    /// True when the downloaded files are a conversion (for example to ONNX or
    /// int8) of the original, which CC-BY says must be indicated.
    pub converted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Source {
    /// Individual files, each hashed on its own (resumable one by one).
    Files { base_url: String, files: Vec<RemoteFile> },
    /// One compressed archive, hashed as a whole and unpacked after download.
    /// Only the listed `files` are extracted, and each is checked on its own.
    Archive {
        url: String,
        size: u64,
        sha256: String,
        format: ArchiveFormat,
        /// Leading folder inside the archive to drop when unpacking.
        strip_prefix: Option<String>,
        /// The files to extract, as paths after `strip_prefix` is removed.
        files: Vec<RemoteFile>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteFile {
    /// Path relative to `base_url` (or the archive) and to the model folder.
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    TarBz2,
}

impl Menu {
    /// The menu built into this engine. Validated; a failure here is a
    /// packaging bug, caught by the tests.
    pub fn bundled() -> Result<Menu> {
        Self::from_json(BUNDLED)
    }

    pub fn from_json(json: &str) -> Result<Menu> {
        let menu: Menu = serde_json::from_str(json)
            .map_err(|e| Error::InvalidMenu(format!("not valid JSON for a menu: {e}")))?;
        menu.validate()?;
        Ok(menu)
    }

    pub fn get(&self, id: &str) -> Result<&ModelEntry> {
        self.models
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| Error::UnknownModel(id.to_string()))
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |msg: String| Err(Error::InvalidMenu(msg));
        if self.schema != SCHEMA {
            return bad(format!("schema {} isn't supported (expected {SCHEMA})", self.schema));
        }
        if self.models.is_empty() {
            return bad("the menu has no models".into());
        }
        let mut seen = HashSet::new();
        for m in &self.models {
            if !is_safe_id(&m.id) {
                return bad(format!("\"{}\" isn't a valid model id", m.id));
            }
            if !seen.insert(m.id.as_str()) {
                return bad(format!("duplicate model id \"{}\"", m.id));
            }
            m.validate().map_err(|e| match e {
                Error::InvalidMenu(msg) => Error::InvalidMenu(format!("{}: {msg}", m.id)),
                other => other,
            })?;
        }
        Ok(())
    }
}

impl ModelEntry {
    fn validate(&self) -> Result<()> {
        let bad = |msg: &str| Err(Error::InvalidMenu(msg.to_string()));
        if self.name.trim().is_empty() || self.backend.trim().is_empty() || self.model_type.trim().is_empty() {
            return bad("name, backend and type are required");
        }
        if self.license.spdx == "CC-BY-4.0"
            && self.license.attribution.as_deref().map_or(true, |a| a.trim().is_empty())
        {
            return bad("a CC-BY-4.0 model needs its attribution text");
        }
        if !self.license.url.starts_with("https://") {
            return bad("the licence URL must be https");
        }
        if self.layout.is_empty() {
            return bad("the layout is empty");
        }
        if self.disk_bytes == 0 || self.download_bytes == 0 {
            return bad("download_bytes and disk_bytes must be set");
        }

        match &self.source {
            Source::Files { base_url, .. } => {
                if !base_url.starts_with("https://") {
                    return bad("base_url must be https");
                }
            }
            Source::Archive { url, size, sha256, strip_prefix, .. } => {
                if !url.starts_with("https://") {
                    return bad("archive url must be https");
                }
                if *size == 0 || !is_sha256(sha256) {
                    return bad("archive needs a size and a sha256");
                }
                if let Some(p) = strip_prefix {
                    if !is_safe_rel_path(p) {
                        return bad("unsafe strip_prefix");
                    }
                }
                if *size != self.download_bytes {
                    return bad("download_bytes must equal the archive size");
                }
            }
        }

        let files = self.files();
        if files.is_empty() {
            return bad("no files listed");
        }
        let mut total = 0u64;
        let mut names = HashSet::new();
        for f in files {
            if !is_safe_rel_path(&f.path) {
                return Err(Error::InvalidMenu(format!("unsafe file path \"{}\"", f.path)));
            }
            if !names.insert(f.path.as_str()) {
                return Err(Error::InvalidMenu(format!("duplicate file \"{}\"", f.path)));
            }
            if f.size == 0 {
                return Err(Error::InvalidMenu(format!("file \"{}\" has no size", f.path)));
            }
            if !is_sha256(&f.sha256) {
                return Err(Error::InvalidMenu(format!("file \"{}\" has a bad sha256", f.path)));
            }
            total += f.size;
        }
        if total != self.disk_bytes {
            return Err(Error::InvalidMenu(format!(
                "file sizes add up to {total}, but disk_bytes is {}",
                self.disk_bytes
            )));
        }
        if matches!(self.source, Source::Files { .. }) && total != self.download_bytes {
            return Err(Error::InvalidMenu(format!(
                "file sizes add up to {total}, but download_bytes is {}",
                self.download_bytes
            )));
        }
        // Each role must name a listed file, or a folder that holds listed files.
        for (role, path) in &self.layout {
            if !is_safe_rel_path(path) {
                return Err(Error::InvalidMenu(format!("unsafe layout path \"{path}\"")));
            }
            let is_file = names.contains(path.as_str());
            let is_dir = files.iter().any(|f| f.path.starts_with(&format!("{path}/")));
            if !is_file && !is_dir {
                return Err(Error::InvalidMenu(format!(
                    "layout role \"{role}\" points at \"{path}\", which isn't a listed file"
                )));
            }
        }
        Ok(())
    }

    /// Whether this install can run the entry at all. Backend support is
    /// checked separately.
    pub fn runs_on(&self, platform: &str, engine_version: &str) -> bool {
        (self.platforms.is_empty() || self.platforms.iter().any(|p| p == platform))
            && self.min_engine.as_deref().map_or(true, |min| version_at_least(engine_version, min))
    }

    /// Every file the model consists of once installed, however it's delivered.
    pub fn files(&self) -> &[RemoteFile] {
        match &self.source {
            Source::Files { files, .. } | Source::Archive { files, .. } => files,
        }
    }

    /// Whether the licence asks for credit to be shown with this model.
    pub fn needs_attribution(&self) -> bool {
        self.license.attribution.is_some()
    }
}

/// Compares dotted version numbers part by part; a part that isn't a number
/// counts as zero.
pub fn version_at_least(have: &str, want: &str) -> bool {
    let parts = |v: &str| {
        let mut p: Vec<u64> = v.split('.').map(|x| x.parse().unwrap_or(0)).collect();
        p.resize(3, 0);
        p
    };
    parts(have) >= parts(want)
}

/// Lowercase letters, digits, `-`, `_` and `.` only, not starting with a dot:
/// safe to use as a folder name.
pub fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

/// A relative path that can't climb out of its folder.
pub fn is_safe_rel_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains(':')
        && p.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_menu_is_valid() {
        Menu::bundled().unwrap();
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(version_at_least("1.10.0", "1.9"));
        assert!(!version_at_least("0.9.9", "1.0.0"));
    }
}
