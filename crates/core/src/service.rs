// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! Everything the engine can do, independent of how it is asked: the desktop
//! program calls this from its pipe, Android links it directly.
//!
//! All state lives under one data directory: `models/`, `backends/` and
//! `custom.json`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use bulbul_engine_protocol::{Licence, MenuEntry, ModelStatus};

use crate::backend::{Backend, Backends, InstalledModel};
use crate::chunk::max_chunk_seconds;
use crate::components::{ComponentStore, Components};
use crate::custom_store::{CustomModel, CustomStore};
use crate::delivery::{fetch_newer, generations, newest};
use crate::download::{CancelToken, Installer, ProgressFn};
use crate::engine::worker_file_name;
use crate::error::{Error, Result};
use crate::menu::{is_safe_id, Menu, ModelEntry, ModelKind};
use crate::python_env;
use crate::server_backend::{Server, ServerBackend, ServerPrograms};
use crate::session::{Session, SessionConfig};
use crate::store::{Status, Store};
use crate::transcriber::{Audio, Transcript};
use crate::worker_backend::WorkerBackend;

/// Used for a model that doesn't say how long a piece it can take.
const DEFAULT_CHUNK_SECONDS: f32 = 30.0;

/// Starts backends. A program placed beside the engine wins over a downloaded
/// one, which is how development builds and bundled installs work.
const LLAMA: &str = "llamacpp";
const WHISPER: &str = "whispercpp";
const RUNNER: &str = "runner";
/// Which builds use the graphics card.
const GPU_VARIANTS: [&str; 2] = ["vulkan", "metal"];

struct Programs {
    cache: PathBuf,
    /// The runner's Python, packages and environments.
    runner_data: PathBuf,
    components: RwLock<Vec<Arc<Components>>>,
    store: ComponentStore,
    beside: Option<PathBuf>,
}

impl Programs {
    fn sherpa(&self) -> Option<PathBuf> {
        let local = self.beside.as_ref().map(|d| d.join(worker_file_name()));
        if let Some(p) = local.filter(|p| p.is_file()) {
            return Some(p);
        }
        self.installed("sherpa", "cpu")
    }

    fn installed(&self, name: &str, variant: &str) -> Option<PathBuf> {
        self.components.read().unwrap_or_else(|e| e.into_inner()).iter()
            .find_map(|list| list.find(name, variant).and_then(|c| self.store.program(c)))
    }

    /// The downloads a server backend needs here: the graphics build and the
    /// CPU one to fall back to, whichever exist.
    fn variants(&self, name: &str) -> Vec<&'static str> {
        let components = self.components();
        ["cpu"].into_iter().chain(GPU_VARIANTS).filter(|v| components.find(name, v).is_some()).collect()
    }

    fn server(&self, name: &str) -> ServerPrograms {
        ServerPrograms {
            cpu: self.installed(name, "cpu"),
            gpu: GPU_VARIANTS.iter().find_map(|v| self.installed(name, v)),
            cache: self.cache.join(name),
            runner: None,
        }
    }

    /// The runner's own files: beside the engine, else downloaded.
    fn runner_root(&self) -> Option<PathBuf> {
        let local = self.beside.as_ref().map(|d| d.join(RUNNER)).filter(|d| d.join("server.py").is_file());
        local.or_else(|| self.installed(RUNNER, "cpu").and_then(|p| p.parent().map(Path::to_path_buf)))
    }

    fn runner(&self) -> ServerPrograms {
        ServerPrograms { cpu: None, gpu: None, cache: self.runner_data.clone(), runner: self.runner_root() }
    }

    /// Whether an adapter could be run here, installed or not.
    fn has_adapter(&self, adapter: &str) -> bool {
        // PyTorch publishes no builds for Intel Macs any more.
        let intel_mac = cfg!(all(target_os = "macos", target_arch = "x86_64"));
        if intel_mac || !is_safe_id(adapter) || self.components().find("uv", "cpu").is_none() {
            return false;
        }
        match self.runner_root() {
            Some(root) => root.join("adapters").join(adapter).join("adapter.py").is_file(),
            None => self.components().find(RUNNER, "cpu").is_some(),
        }
    }

    fn ready(&self, backend: &str, model_type: &str) -> bool {
        match backend {
            "sherpa" => self.sherpa().is_some(),
            RUNNER if is_safe_id(model_type) => self.runner_root().is_some_and(|root| {
                let adapter = root.join("adapters").join(model_type);
                adapter.join("adapter.py").is_file()
                    && python_env::installed_python(&self.runner_data, &adapter).is_some()
            }),
            LLAMA | WHISPER => {
                let server = self.server(backend);
                server.cpu.is_some() || server.gpu.is_some()
            }
            _ => false,
        }
    }

    // Only programs from verified catalogs can be selected by a receipt.
    fn installed_components(&self) -> Vec<(crate::components::Component, PathBuf)> {
        let platform = crate::engine::platform_key();
        let mut seen = std::collections::HashSet::new();
        let mut installed = Vec::new();
        for list in self.components.read().unwrap_or_else(|e| e.into_inner()).iter() {
            for c in &list.components {
                if Some(c.platform.as_str()) == platform {
                    if let Some(path) = self.store.program(c) {
                        if seen.insert(path.clone()) {
                            installed.push((c.clone(), path));
                        }
                    }
                }
            }
        }
        installed
    }

    fn receipt(&self, model: &InstalledModel) -> PathBuf {
        use sha2::{Digest, Sha256};
        let id = crate::download::hex(&Sha256::digest(model.id.as_bytes()));
        self.cache.join("working").join(id)
    }

    fn components(&self) -> Arc<Components> {
        self.components.read().unwrap_or_else(|e| e.into_inner())[0].clone()
    }
}

struct Registry(Arc<Programs>);

impl Backends for Registry {
    fn supports(&self, backend: &str, model_type: &str) -> bool {
        match backend {
            "sherpa" => ModelKind::parse(model_type).is_some(),
            // The servers read the model type from the file itself.
            LLAMA | WHISPER => self.0.ready(backend, model_type) || !self.0.variants(backend).is_empty(),
            RUNNER => self.0.has_adapter(model_type),
            _ => false,
        }
    }

    fn remember(&self, model: &InstalledModel, program: &Path) {
        let path = self.0.receipt(model);
        if let Some((c, _)) = self.0.installed_components().into_iter().find(|(_, p)| p == program) {
            let _ = std::fs::create_dir_all(self.0.cache.join("working"));
            if let Err(e) = std::fs::write(path, c.sha256) {
                eprintln!("could not remember working backend: {e}");
            }
        }
    }

    fn previous(&self, model: &InstalledModel, failed: &Path) -> Option<Box<dyn Backend>> {
        let digest = std::fs::read_to_string(self.0.receipt(model)).ok()?;
        let (_, path) = self.0.installed_components().into_iter()
            .find(|(c, p)| c.sha256 == digest && c.name == model.backend && p != failed)?;
        let name = model.backend.as_str();
        if name == "sherpa" { return Some(Box::new(WorkerBackend::new(path))); }
        let mut programs = ServerPrograms {
            cpu: Some(path.clone()), gpu: None, cache: self.0.cache.join(name), runner: None,
        };
        let server = match name {
            LLAMA => Server::Llama,
            WHISPER => Server::Whisper,
            RUNNER => {
                programs.cache = self.0.runner_data.clone();
                programs.runner = Some(path.parent()?.to_owned());
                Server::Runner
            }
            _ => return None,
        };
        Some(Box::new(ServerBackend::new(server, programs).ok()?))
    }

    fn create(&self, backend: &str) -> Result<Box<dyn Backend>> {
        match backend {
            "sherpa" => {
                let program = self.0.sherpa().ok_or_else(|| {
                    Error::Unsupported("the speech backend for this model isn't installed".into())
                })?;
                Ok(Box::new(WorkerBackend::new(program)))
            }
            LLAMA => Ok(Box::new(ServerBackend::new(Server::Llama, self.0.server(LLAMA))?)),
            WHISPER => Ok(Box::new(ServerBackend::new(Server::Whisper, self.0.server(WHISPER))?)),
            RUNNER => Ok(Box::new(ServerBackend::new(Server::Runner, self.0.runner())?)),
            other => Err(Error::Unsupported(format!("this engine has no {other} backend"))),
        }
    }
}

pub struct Service {
    menu: RwLock<Arc<Menu>>,
    cache: PathBuf,
    installer: Installer,
    programs: Arc<Programs>,
    registry: Arc<Registry>,
    session: Arc<Session>,
    custom: Mutex<CustomStore>,
    refresh_lock: tokio::sync::Mutex<()>,
    provisioning: tokio::sync::Mutex<()>,
    downloads: Mutex<HashMap<String, CancelToken>>,
    /// CPU threads; 0 lets the backend decide.
    threads: AtomicU32,
}

/// A lock that a panic elsewhere doesn't make unusable.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Reservation {
    service: Arc<Service>,
    id: String,
    cancel: CancelToken,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        lock(&self.service.downloads).remove(&self.id);
    }
}

impl Service {
    /// `beside` is the folder of the engine program, if it may hold backends.
    /// Must be called inside a Tokio runtime.
    pub fn open(data_dir: &Path, beside: Option<PathBuf>) -> Result<Arc<Service>> {
        std::fs::create_dir_all(data_dir).map_err(|e| Error::io(data_dir, e))?;
        let cache = data_dir.join("cache");
        let programs = Arc::new(Programs {
            cache: cache.clone(),
            runner_data: data_dir.join(RUNNER),
            components: RwLock::new(generations(&cache, Components::bundled()?).into_iter().map(Arc::new).collect()),
            store: ComponentStore::new(data_dir.join("backends")),
            // Published engines must never prefer a loose executable or adapter.
            beside: if option_env!("BULBUL_ENGINE_PUBLIC_KEY").is_some() { None } else { beside },
        });
        let registry = Arc::new(Registry(programs.clone()));
        let session = Session::new(registry.clone(), SessionConfig::default());
        session.spawn_idle_reaper();
        Ok(Arc::new(Service {
            menu: RwLock::new(Arc::new(newest(&cache, Menu::bundled()?))),
            cache,
            installer: Installer::new(Store::new(data_dir.join("models")))?,
            programs,
            registry,
            session,
            custom: Mutex::new(CustomStore::open(data_dir.join("custom.json"))?),
            refresh_lock: Default::default(),
            provisioning: Default::default(),
            downloads: Mutex::new(HashMap::new()),
            threads: AtomicU32::new(0),
        }))
    }

    fn current_menu(&self) -> Arc<Menu> {
        self.menu.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Takes a newer published menu and component list, if there are any.
    pub async fn refresh(&self) -> Result<()> {
        let _refresh = self.refresh_lock.lock().await;
        let have = self.programs.components().version;
        if let Some(c) = fetch_newer::<Components>(&self.installer, &self.cache, have).await? {
            self.programs.components.write().unwrap_or_else(|e| e.into_inner()).insert(0, Arc::new(c));
        }
        let have = self.current_menu().version;
        if let Some(m) = fetch_newer::<Menu>(&self.installer, &self.cache, have).await? {
            *self.menu.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(m);
        }
        Ok(())
    }

    /// The models this engine can run here, with what's on disk for each.
    pub fn menu(&self) -> Result<Vec<MenuEntry>> {
        let mut out = Vec::new();
        for m in &self.current_menu().models {
            if !m.runs_on(std::env::consts::OS, env!("CARGO_PKG_VERSION"))
                || !self.registry.supports(&m.backend, &m.model_type)
            {
                continue;
            }
            out.push(self.describe(m)?);
        }
        for c in lock(&self.custom).all() {
            let mut entry = describe_custom(c);
            entry.downloading = lock(&self.downloads).contains_key(&c.id);
            if entry.status == ModelStatus::Installed && !self.programs.ready(&c.backend, &c.model_type) {
                entry.status = ModelStatus::DependenciesMissing;
            }
            out.push(entry);
        }
        Ok(out)
    }

    fn describe(&self, m: &ModelEntry) -> Result<MenuEntry> {
        let store = self.installer.store();
        let (status, verified) = match store.status(m)? {
            Status::NotInstalled => (ModelStatus::NotInstalled, false),
            Status::Incomplete => (ModelStatus::Incomplete, false),
            Status::Installed { verified: false } if store.stale_manifest(m)? =>
                (ModelStatus::RepairRequired, false),
            Status::Installed { verified } if !self.programs.ready(&m.backend, &m.model_type) =>
                (ModelStatus::DependenciesMissing, verified),
            Status::Installed { verified } => (ModelStatus::Installed, verified),
        };
        let partial_bytes = match status {
            ModelStatus::Installed | ModelStatus::DependenciesMissing => 0,
            _ => store.disk_usage(&m.id)?,
        };
        Ok(MenuEntry {
            id: m.id.clone(),
            name: m.name.clone(),
            claims: m.claims.clone(),
            backend: m.backend.clone(),
            languages: m.languages.clone(),
            multilingual: m.multilingual,
            supports_beam: crate::session::supports_beam(&m.backend, &m.model_type),
            supports_hotwords: crate::session::supports_beam(&m.backend, &m.model_type),
            experimental: m.experimental,
            licence: Some(Licence {
                spdx: m.license.spdx.clone(),
                author: m.license.author.clone(),
                url: m.license.url.clone(),
                attribution: m.license.attribution.clone(),
                converted: m.license.converted,
            }),
            download_bytes: m.download_bytes,
            disk_bytes: m.disk_bytes,
            memory_mb: m.memory_mb,
            estimated_weight_mib: Some(m.disk_bytes.div_ceil(1 << 20)),
            status,
            verified,
            partial_bytes,
            downloading: lock(&self.downloads).contains_key(&m.id),
            custom: false,
        })
    }

    /// Reserve synchronously so a following Cancel always sees the token.
    pub fn install(self: &Arc<Self>, id: &str, progress: ProgressFn)
        -> impl std::future::Future<Output = Result<()>> + Send + 'static + use<>
    {
        let reservation = {
            let mut downloads = lock(&self.downloads);
            if downloads.contains_key(id) {
                Err(Error::Engine(format!("{id} is already downloading")))
            } else {
                let cancel = CancelToken::new();
                downloads.insert(id.to_owned(), cancel.clone());
                Ok(Reservation { service: self.clone(), id: id.to_owned(), cancel })
            }
        };
        async move {
            let job = reservation?;
            job.service.install_reserved(&job.id, &job.cancel, progress).await
        }
    }

    async fn install_reserved(&self, id: &str, cancel: &CancelToken, progress: ProgressFn) -> Result<()> {
        let menu = self.current_menu();
        let custom = lock(&self.custom).get(id).cloned();
        let (backend, kind) = if let Some(c) = &custom {
            c.paths()?;
            (&c.backend, &c.model_type)
        } else {
            let entry = menu.get(id)?;
            if !entry.runs_on(std::env::consts::OS, env!("CARGO_PKG_VERSION")) {
                return Err(Error::Unsupported(format!("{id} is unavailable on this platform or engine version")));
            }
            (&entry.backend, &entry.model_type)
        };
        if !self.registry.supports(backend, kind) {
            return Err(Error::Unsupported(format!("this engine can't run {id}")));
        }
        {
            // Shared archives and Python environments have one writer. Model
            // downloads run independently once their dependencies are ready.
            let _guard = self.provisioning.lock().await;
            if cancel.is_cancelled() { return Err(Error::Cancelled); }
            if !self.programs.ready(backend, kind) || matches!(backend.as_str(), LLAMA | WHISPER) {
                self.ensure_backend(backend, kind, cancel, progress.clone()).await?;
            }
        }
        if cancel.is_cancelled() { return Err(Error::Cancelled); }
        if custom.is_some() { return Ok(()); }
        self.installer.install(menu.get(id)?, cancel, progress).await
    }

    async fn ensure_backend(
        &self,
        backend: &str,
        model_type: &str,
        cancel: &CancelToken,
        on_progress: ProgressFn,
    ) -> Result<()> {
        if backend == RUNNER {
            return self.ensure_runner(model_type, cancel, on_progress).await;
        }
        if backend == "sherpa" && self.programs.sherpa().is_some() {
            return Ok(());
        }
        let variants = match backend {
            "sherpa" => vec!["cpu"],
            _ => self.programs.variants(backend),
        };
        let components = self.programs.components();
        let wanted: Vec<_> = variants.iter().filter_map(|v| components.find(backend, v)).collect();
        if wanted.is_empty() {
            return Err(Error::Unsupported(format!("there is no {backend} backend for this computer yet")));
        }
        let has_cpu = wanted.iter().any(|c| c.variant == "cpu");
        for component in wanted {
            let optional = has_cpu && component.variant != "cpu";
            if optional && !self.session.wants_gpu() {
                continue;
            }
            if let Err(e) = self.programs.store.install(&self.installer, component, cancel, on_progress.clone()).await {
                if !optional || cancel.is_cancelled() {
                    return Err(e);
                }
                eprintln!("{} unavailable, using CPU: {e}", component.variant);
            }
        }
        Ok(())
    }

    /// uv, the runner's files and the adapter's Python environment.
    async fn ensure_runner(&self, adapter: &str, cancel: &CancelToken, on_progress: ProgressFn) -> Result<()> {
        let missing = || Error::Unsupported("the Python runner isn't available for this computer yet".into());
        let components = self.programs.components();
        let uv = components.find("uv", "cpu").ok_or_else(missing)?;
        let uv = self.programs.store.install(&self.installer, uv, cancel, on_progress.clone()).await?;
        if self.programs.runner_root().is_none() {
            let runner = components.find(RUNNER, "cpu").ok_or_else(missing)?;
            self.programs.store.install(&self.installer, runner, cancel, on_progress.clone()).await?;
        }
        let root = self.programs.runner_root().ok_or_else(missing)?;
        let adapter = root.join("adapters").join(adapter);
        python_env::build(&uv, &self.programs.runner_data, &adapter, cancel, on_progress).await
    }

    /// Stops a download; what arrived is kept so it can resume.
    pub fn cancel(&self, id: &str) {
        if let Some(token) = lock(&self.downloads).get(id) {
            token.cancel();
        }
    }

    pub fn cancel_all(&self) {
        lock(&self.downloads).values().for_each(CancelToken::cancel);
    }

    /// Removes a downloaded model, or forgets a user's own one (their folder is
    /// left alone).
    pub async fn delete(&self, id: &str) -> Result<()> {
        if lock(&self.downloads).contains_key(id) {
            return Err(Error::Engine("cancel the download before deleting the model".into()));
        }
        if self.session.loaded_model().await.as_deref() == Some(id) {
            self.session.unload().await;
        }
        if lock(&self.custom).remove(id)? {
            return Ok(());
        }
        self.installer.store().remove(id)
    }

    pub fn add_custom(&self, model: CustomModel) -> Result<()> {
        if self.current_menu().get(&model.id).is_ok() {
            return Err(Error::Engine(format!("\"{}\" is already a model on the menu", model.id)));
        }
        lock(&self.custom).add(model)
    }

    /// The installed model `id`, ready for a backend.
    fn resolve(&self, id: &str) -> Result<InstalledModel> {
        let num_threads = Some(self.threads.load(Ordering::Relaxed)).filter(|n| *n > 0);
        if let Some(c) = lock(&self.custom).get(id) {
            return Ok(InstalledModel {
                id: c.id.clone(),
                backend: c.backend.clone(),
                model_type: c.model_type.clone(),
                paths: c.paths()?,
                num_threads,
                max_chunk_seconds: ModelKind::parse(&c.model_type).map_or(DEFAULT_CHUNK_SECONDS, max_chunk_seconds),
            });
        }
        let menu = self.current_menu();
        let entry = menu.get(id)?;
        if !entry.runs_on(std::env::consts::OS, env!("CARGO_PKG_VERSION")) {
            return Err(Error::Unsupported(format!("{id} is unavailable on this platform or engine version")));
        }
        let store = self.installer.store();
        match store.status(entry)? {
            Status::Installed { verified: true } => {}
            Status::Installed { verified: false } if !store.stale_manifest(entry)? => {}
            _ => return Err(Error::NotInstalled(entry.id.clone())),
        }
        let mut paths = BTreeMap::new();
        for role in entry.layout.keys() {
            paths.insert(role.clone(), store.path_for(entry, role)?);
        }
        let max_chunk_seconds = entry
            .max_chunk_seconds
            .or_else(|| ModelKind::parse(&entry.model_type).map(max_chunk_seconds))
            .unwrap_or(DEFAULT_CHUNK_SECONDS);
        Ok(InstalledModel {
            id: entry.id.clone(),
            backend: entry.backend.clone(),
            model_type: entry.model_type.clone(),
            paths,
            num_threads,
            max_chunk_seconds,
        })
    }

    pub async fn load(&self, id: &str) -> Result<()> {
        let model = self.resolve(id)?;
        self.session.load(&model).await
    }

    pub async fn transcribe(&self, id: &str, audio: &Audio, language: Option<&str>) -> Result<Transcript> {
        self.decode_piece(id, audio, language, &[], true).await
    }

    pub async fn decode_piece(&self, id: &str, audio: &Audio, language: Option<&str>, hotwords: &[String], finished: bool) -> Result<Transcript> {
        let model = self.resolve(id)?;
        let menu = self.current_menu();
        let language = language.or_else(|| {
            let entry = menu.get(id).ok()?;
            match entry.languages.as_slice() {
                [only] if entry.backend == WHISPER && !entry.multilingual => Some(only.as_str()),
                _ => None,
            }
        });
        if !hotwords.is_empty() && !crate::session::supports_beam(&model.backend, &model.model_type) {
            return Err(Error::Unsupported("this model does not support hotwords".into()));
        }
        self.session.decode_piece(&model, audio, language, hotwords, finished).await
    }

    pub async fn finish_stream(&self) {
        self.session.finish_stream().await;
    }

    /// Explicit maintenance only. Keep the two latest installed copies of
    /// each variant plus every model's working revision. Never scan user folders.
    pub async fn prune(&self) -> Result<()> {
        let _guard = self.provisioning.lock().await;
        if self.session.loaded_model().await.is_some() || !lock(&self.downloads).is_empty() {
            return Err(Error::Engine("unload and finish downloads before pruning".into()));
        }
        let mut protected = std::collections::HashSet::new();
        let working = self.cache.join("working");
        if working.exists() {
            for file in std::fs::read_dir(&working).map_err(|e| Error::io(&working, e))? {
                let path = file.map_err(|e| Error::io(&working, e))?.path();
                protected.insert(std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?);
            }
        }
        let mut counts = HashMap::new();
        for (c, _) in self.programs.installed_components() {
            let count = counts.entry((c.name.clone(), c.variant.clone())).or_insert(0);
            *count += 1;
            if *count > 2 && !protected.contains(&c.sha256) {
                let dir = self.programs.store.dir(&c);
                std::fs::remove_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
            }
        }
        Ok(())
    }

    pub async fn unload(&self) {
        self.session.unload().await;
    }

    pub fn set_beam(&self, width: u8) {
        self.session.set_beam(width);
    }

    pub fn set_low_memory(&self, enabled: bool) {
        self.session.set_low_memory(enabled);
    }

    /// The user's preferences; `None` leaves a setting as it is.
    pub fn settings(&self, idle_unload_seconds: Option<u64>, num_threads: Option<u32>, use_gpu: Option<bool>) {
        if let Some(s) = idle_unload_seconds {
            self.session.set_idle_unload(Duration::from_secs(s));
        }
        if let Some(n) = num_threads {
            self.threads.store(n, Ordering::Relaxed);
        }
        if let Some(g) = use_gpu {
            self.session.set_use_gpu(g);
        }
    }
}

fn describe_custom(c: &CustomModel) -> MenuEntry {
    let found = c.paths();
    let disk_bytes = found
        .as_ref()
        .map(|paths| paths.values().filter_map(|p| std::fs::metadata(p).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum())
        .unwrap_or(0);
    MenuEntry {
        id: c.id.clone(),
        name: c.name.clone(),
        claims: "Your own model.".into(),
        backend: c.backend.clone(),
        languages: Vec::new(),
        multilingual: true,
        supports_beam: crate::session::supports_beam(&c.backend, &c.model_type),
        supports_hotwords: crate::session::supports_beam(&c.backend, &c.model_type),
        experimental: false,
        licence: None,
        download_bytes: 0,
        disk_bytes,
        memory_mb: None,
        estimated_weight_mib: None,
        // A moved or emptied folder reads as not installed, so the app says so
        // instead of failing at dictation time.
        status: if found.is_ok() { ModelStatus::Installed } else { ModelStatus::NotInstalled },
        verified: false,
        partial_bytes: 0,
        downloading: false,
        custom: true,
    }
}
