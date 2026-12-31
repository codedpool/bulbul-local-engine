// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The list of models the user added from their own folders, kept in
//! `custom.json`. Only the list is ours: the folders are never changed or
//! deleted.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::custom::detect_layout;
use crate::error::{Error, Result};
use crate::menu::{is_safe_id, ModelKind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomModel {
    pub id: String,
    pub name: String,
    pub backend: String,
    pub model_type: String,
    pub folder: PathBuf,
}

impl CustomModel {
    /// Role to absolute path, found afresh so a changed folder is noticed.
    pub fn paths(&self) -> Result<std::collections::BTreeMap<String, PathBuf>> {
        detect(&self.backend, &self.model_type, &self.folder)
    }
}

/// Finds the files a model of this type needs in `folder`.
fn detect(backend: &str, model_type: &str, folder: &Path) -> Result<std::collections::BTreeMap<String, PathBuf>> {
    match (backend, ModelKind::parse(model_type)) {
        ("sherpa", Some(kind)) => detect_layout(kind, folder),
        ("llamacpp", _) => detect_gguf(folder),
        ("whispercpp", _) => detect_ggml(folder),
        // A transformers-style model folder; the adapter reads the rest.
        ("runner", _) if folder.join("config.json").is_file() => {
            Ok([("config".to_string(), folder.join("config.json"))].into())
        }
        _ => Err(Error::Unsupported(format!("your own {model_type} models aren't supported yet"))),
    }
}

/// whisper.cpp models are one `ggml-*.bin` file.
fn detect_ggml(folder: &Path) -> Result<std::collections::BTreeMap<String, PathBuf>> {
    let mut models = Vec::new();
    for item in fs::read_dir(folder).map_err(|e| Error::io(folder, e))? {
        let item = item.map_err(|e| Error::io(folder, e))?;
        let name = item.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("ggml-") && name.ends_with(".bin") && !name.contains("silero") {
            models.push(item.path());
        }
    }
    models.sort();
    match models.into_iter().next() {
        Some(model) => Ok([("model".to_string(), model)].into()),
        None => Err(Error::Unsupported("that folder needs a ggml-*.bin model".into())),
    }
}

/// A GGUF model and its audio projector (`mmproj*.gguf`). With several models
/// the smallest wins: it is the most compressed one.
fn detect_gguf(folder: &Path) -> Result<std::collections::BTreeMap<String, PathBuf>> {
    let mut models = Vec::new();
    let mut projectors = Vec::new();
    for item in fs::read_dir(folder).map_err(|e| Error::io(folder, e))? {
        let item = item.map_err(|e| Error::io(folder, e))?;
        let name = item.file_name().to_string_lossy().to_lowercase();
        if !name.ends_with(".gguf") {
            continue;
        }
        let size = item.metadata().map_err(|e| Error::io(folder, e))?.len();
        let found = (size, item.path());
        if name.contains("mmproj") {
            projectors.push(found);
        } else {
            models.push(found);
        }
    }
    models.sort();
    projectors.sort();
    match (models.into_iter().next(), projectors.into_iter().next()) {
        (Some((_, model)), Some((_, mmproj))) => {
            Ok([("model".to_string(), model), ("mmproj".to_string(), mmproj)].into())
        }
        _ => Err(Error::Unsupported("that folder needs a model .gguf and an mmproj .gguf".into())),
    }
}

#[derive(Debug, Clone)]
pub struct CustomStore {
    file: PathBuf,
    models: Vec<CustomModel>,
}

impl CustomStore {
    /// A missing file is an empty list. A damaged one is an error, so it isn't
    /// silently overwritten.
    pub fn open(file: impl Into<PathBuf>) -> Result<CustomStore> {
        let file = file.into();
        let models = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| Error::InvalidMenu(format!("{} isn't readable: {e}", file.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(Error::io(file, e)),
        };
        Ok(CustomStore { file, models })
    }

    pub fn all(&self) -> &[CustomModel] {
        &self.models
    }

    pub fn get(&self, id: &str) -> Option<&CustomModel> {
        self.models.iter().find(|m| m.id == id)
    }

    /// Checks the folder, then saves the model. An existing id is replaced.
    pub fn add(&mut self, model: CustomModel) -> Result<()> {
        if !is_safe_id(&model.id) {
            return Err(Error::UnsafeId(model.id));
        }
        detect(&model.backend, &model.model_type, &model.folder)?;
        self.models.retain(|m| m.id != model.id);
        self.models.push(model);
        self.save()
    }

    /// True when there was such a model.
    pub fn remove(&mut self, id: &str) -> Result<bool> {
        let before = self.models.len();
        self.models.retain(|m| m.id != id);
        if self.models.len() == before {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    fn save(&self) -> Result<()> {
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let json = serde_json::to_vec_pretty(&self.models).map_err(|e| Error::Engine(e.to_string()))?;
        // Written beside and renamed, so a crash can't leave half a list.
        let next = self.file.with_extension("json.new");
        fs::write(&next, json).map_err(|e| Error::io(&next, e))?;
        fs::rename(&next, &self.file).map_err(|e| Error::io(&self.file, e))
    }
}
