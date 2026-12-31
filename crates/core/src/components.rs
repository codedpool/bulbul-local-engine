// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Backend builds, downloaded the first time a model needs one.
//!
//! `components.json` lists them per platform with checksums. Each is unpacked
//! into `backends/<name>/<version>-<variant>/`.

use std::fs;
use std::path::{Component as PathPart, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::download::{CancelToken, Installer, Phase, Progress, ProgressFn};
use crate::engine::platform_key;
use crate::error::{Error, Result};
use crate::menu::{is_safe_id, is_safe_rel_path, RemoteFile};

pub const SCHEMA: u32 = 1;
const BUNDLED: &str = include_str!("../components.json");
const MARKER: &str = ".complete";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Zip,
    TarGz,
    TarBz2,
    /// A single gzip-compressed program.
    Gz,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Component {
    pub name: String,
    pub version: String,
    /// As [`platform_key`] spells it.
    pub platform: String,
    /// `cpu`, `vulkan` or `metal`.
    pub variant: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub format: Format,
    /// The program to run, relative to the unpacked folder.
    pub program: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Components {
    pub schema: u32,
    /// Only ever goes up.
    pub version: u64,
    pub components: Vec<Component>,
}

impl Components {
    pub fn bundled() -> Result<Components> {
        Self::from_json(BUNDLED)
    }

    pub fn from_json(json: &str) -> Result<Components> {
        let list: Components = serde_json::from_str(json)
            .map_err(|e| Error::InvalidMenu(format!("the component list isn't valid: {e}")))?;
        list.validate()?;
        Ok(list)
    }

    fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::InvalidMenu(format!("component list: {m}")));
        if self.schema != SCHEMA {
            return bad(format!("schema {} isn't supported", self.schema));
        }
        for c in &self.components {
            if !is_safe_id(&c.name) || !is_safe_id(&c.variant) || !is_safe_id(&c.version.to_ascii_lowercase()) {
                return bad(format!("{}: unsafe name, version or variant", c.name));
            }
            if !c.url.starts_with("https://") || c.size == 0 || c.sha256.len() != 64 {
                return bad(format!("{}: needs an https URL, a size and a sha256", c.name));
            }
            if !is_safe_rel_path(&c.program) {
                return bad(format!("{}: unsafe program path", c.name));
            }
        }
        Ok(())
    }

    /// The build of `name` for this computer in the given variant.
    pub fn find(&self, name: &str, variant: &str) -> Option<&Component> {
        let platform = platform_key()?;
        self.components.iter().find(|c| c.name == name && c.variant == variant && c.platform == platform)
    }
}

/// Where unpacked backends live.
#[derive(Debug, Clone)]
pub struct ComponentStore {
    root: PathBuf,
}

impl ComponentStore {
    /// `root` is the `backends` folder of the data directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        ComponentStore { root: root.into() }
    }

    pub(crate) fn dir(&self, c: &Component) -> PathBuf {
        self.root.join(&c.name).join(format!("{}-{}", c.version, c.variant))
    }

    /// The program's path, if the component is fully installed.
    pub fn program(&self, c: &Component) -> Option<PathBuf> {
        let dir = self.dir(c);
        let program = dir.join(&c.program);
        (program.is_file() && fs::read(dir.join(MARKER)).is_ok_and(|v| v == c.sha256.as_bytes())).then_some(program)
    }

    /// Downloads, checks and unpacks `c`. Returns the program's path.
    pub async fn install(
        &self,
        installer: &Installer,
        c: &Component,
        cancel: &CancelToken,
        on_progress: ProgressFn,
    ) -> Result<PathBuf> {
        if let Some(program) = self.program(c) {
            return Ok(program);
        }
        let dir = self.dir(c);
        let work = self.root.join(".work").join(format!("{}-{}-{}", c.name, c.version, c.variant));
        fs::create_dir_all(&work).map_err(|e| Error::io(&work, e))?;
        // The archive and its contents sit side by side while unpacking; a
        // factor of four covers how well these archives compress.
        installer.ensure_space(&work, c.size.saturating_mul(4))?;

        let archive = work.join("archive");
        let listed = RemoteFile { path: "archive".into(), size: c.size, sha256: c.sha256.clone() };
        installer.download_verified(&c.url, &archive, &listed, cancel, &c.name, on_progress.clone()).await?;

        on_progress(Progress { model_id: c.name.clone(), phase: Phase::Unpacking, bytes_done: 0, bytes_total: c.size });
        let staged = work.join("new");
        let _ = fs::remove_dir_all(&staged);
        fs::create_dir_all(&staged).map_err(|e| Error::io(&staged, e))?;
        {
            let (archive, staged, format, program, cancel) =
                (archive.clone(), staged.clone(), c.format, c.program.clone(), cancel.clone());
            tokio::task::spawn_blocking(move || unpack(&archive, &staged, format, &program, &cancel))
                .await
                .map_err(|e| Error::Archive(e.to_string()))??;
        }
        let program = staged.join(&c.program);
        if !program.is_file() {
            return Err(Error::Archive(format!("the archive has no {}", c.program)));
        }
        make_executable(&program)?;
        fs::write(staged.join(MARKER), c.sha256.as_bytes()).map_err(|e| Error::io(&staged, e))?;

        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let _ = fs::remove_dir_all(&dir);
        fs::rename(&staged, &dir).map_err(|e| Error::io(&dir, e))?;
        let _ = fs::remove_dir_all(&work);
        Ok(dir.join(&c.program))
    }
}

/// Unpacks everything, refusing anything that would land outside `into`.
fn unpack(archive: &Path, into: &Path, format: Format, program: &str, cancel: &CancelToken) -> Result<()> {
    let open = || fs::File::open(archive).map_err(|e| Error::io(archive, e));
    match format {
        Format::Zip => unpack_zip(open()?, into, cancel),
        Format::TarGz => unpack_tar(flate2::read::GzDecoder::new(open()?), into, cancel),
        Format::TarBz2 => unpack_tar(bzip2::read::BzDecoder::new(open()?), into, cancel),
        Format::Gz => {
            let target = into.join(program);
            let mut out = fs::File::create(&target).map_err(|e| Error::io(&target, e))?;
            let mut input = flate2::read::GzDecoder::new(open()?);
            std::io::copy(&mut input, &mut out).map_err(|e| Error::Archive(e.to_string()))?;
            Ok(())
        }
    }
}

fn unpack_zip(file: fs::File, into: &Path, cancel: &CancelToken) -> Result<()> {
    let bad = |m: String| Error::Archive(m);
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
    for i in 0..zip.len() {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut entry = zip.by_index(i).map_err(|e| bad(e.to_string()))?;
        // `enclosed_name` rejects absolute paths and paths that climb out.
        let Some(rel) = entry.enclosed_name() else { return Err(bad("the archive has an unsafe path".into())) };
        if entry.is_symlink() {
            return Err(bad("the archive has a link, which isn't allowed in a zip".into()));
        }
        let target = into.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| Error::io(&target, e))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        let mut out = fs::File::create(&target).map_err(|e| Error::io(&target, e))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| bad(e.to_string()))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o755))
                .map_err(|e| Error::io(&target, e))?;
        }
    }
    Ok(())
}

fn unpack_tar<R: std::io::Read>(input: R, into: &Path, cancel: &CancelToken) -> Result<()> {
    let bad = |m: String| Error::Archive(m);
    let mut tar = tar::Archive::new(input);
    for entry in tar.entries().map_err(|e| bad(e.to_string()))? {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut entry = entry.map_err(|e| bad(e.to_string()))?;
        // Shared libraries arrive as chains of links; a link may only point
        // at something beside it or below.
        if let Some(link) = entry.link_name().map_err(|e| bad(e.to_string()))? {
            if link.components().any(|c| !matches!(c, PathPart::Normal(_) | PathPart::CurDir)) {
                return Err(bad("the archive has a link that points outside".into()));
            }
        }
        // `unpack_in` skips paths that would climb out of `into`.
        if !entry.unpack_in(into).map_err(|e| bad(e.to_string()))? {
            return Err(bad("the archive has an unsafe path".into()));
        }
    }
    Ok(())
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| Error::io(path, e))?;
    }
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_list_is_valid() {
        Components::bundled().unwrap();
    }
}
