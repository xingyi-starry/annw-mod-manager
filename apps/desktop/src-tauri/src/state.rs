use crate::error::CommandResult;
use annw_mod_core::{InstallationPlan, ModManifest};
use annw_mod_local::{DeploymentPlan, GameCandidate, LocalManager, LocalStore, SteamDiscovery};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_OPERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct TrustedSnapshot {
    pub index: annw_mod_core::RegistryIndex,
    pub manifests:
        BTreeMap<annw_mod_core::ModId, BTreeMap<annw_mod_core::PackageVersion, ModManifest>>,
    pub runtimes: BTreeMap<String, BTreeMap<String, annw_mod_core::RuntimeManifest>>,
    pub verified_at: String,
}

#[derive(Clone, Debug)]
pub struct PendingInstall {
    pub root: PathBuf,
    pub instance_key: String,
    pub assembly_sha256: String,
    pub generation: u64,
    pub update: bool,
    pub installation: Option<InstallationPlan>,
    pub runtime: Option<annw_mod_core::RuntimeManifest>,
    pub runtime_manifest_sha256: Option<String>,
    pub manifest_hashes: BTreeMap<String, String>,
    pub deployment: DeploymentPlan,
}

#[derive(Clone, Debug)]
pub struct PendingUninstall {
    pub root: PathBuf,
    pub instance_key: String,
    pub assembly_sha256: String,
    pub generation: u64,
    pub mod_id: String,
    pub runtime: bool,
    pub version: String,
    pub deployment: DeploymentPlan,
}

#[derive(Clone, Debug)]
pub enum PendingPlan {
    Install(Box<PendingInstall>),
    Uninstall(Box<PendingUninstall>),
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopSession {
    pub last_selected_root: Option<PathBuf>,
}

#[derive(Clone)]
pub struct AppState {
    pub(crate) inner: Arc<AppStateInner>,
}

pub struct AppStateInner {
    pub store: LocalStore,
    pub manager: LocalManager,
    pub selected_root: RwLock<Option<PathBuf>>,
    pub snapshot: RwLock<Option<TrustedSnapshot>>,
    pub pending: Mutex<HashMap<String, PendingPlan>>,
    pub work_lock: Mutex<()>,
    pub refresh_lock: Mutex<()>,
}

impl AppState {
    pub fn initialize() -> CommandResult<Self> {
        let store = LocalStore::bootstrap_default()?;
        // Migrate the former automatically persisted default. Runtime routing only
        // distinguishes an empty override from a configured mirror.
        if store.settings()?.api_host.as_deref() == Some(crate::registry::DEFAULT_API_HOST) {
            store.update_settings(|settings| settings.api_host = None)?;
        }
        let selected_root = read_session(store.paths().root.join("session.json"))?
            .last_selected_root
            .filter(|root| root.is_dir());
        let state = Self::with_store(store, selected_root);
        if state.selected_root().is_none() {
            let report = SteamDiscovery::default().discover();
            select_startup_root(&state, &report.candidates)?;
        }
        Ok(state)
    }

    #[cfg(test)]
    pub fn initialize_for_test(store_root: &Path) -> CommandResult<Self> {
        let store = LocalStore::bootstrap(store_root)?;
        Ok(Self::with_store(store, None))
    }

    fn with_store(store: LocalStore, selected_root: Option<PathBuf>) -> Self {
        let manager = LocalManager::new(store.clone());
        Self {
            inner: Arc::new(AppStateInner {
                store,
                manager,
                selected_root: RwLock::new(selected_root),
                snapshot: RwLock::new(None),
                pending: Mutex::new(HashMap::new()),
                work_lock: Mutex::new(()),
                refresh_lock: Mutex::new(()),
            }),
        }
    }

    pub fn save_selected_root(&self, root: Option<PathBuf>) -> CommandResult<()> {
        let path = self.inner.store.paths().root.join("session.json");
        let session = DesktopSession {
            last_selected_root: root.clone(),
        };
        write_json_atomic(&path, &session)?;
        *self
            .inner
            .selected_root
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = root;
        self.invalidate_pending();
        Ok(())
    }

    pub fn selected_root(&self) -> Option<PathBuf> {
        self.inner
            .selected_root
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn snapshot(&self) -> Option<TrustedSnapshot> {
        self.inner
            .snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn replace_snapshot(&self, snapshot: TrustedSnapshot) {
        *self
            .inner
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
        self.invalidate_pending();
    }

    pub fn invalidate_pending(&self) {
        self.inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

pub fn select_startup_root(
    state: &AppState,
    candidates: &[GameCandidate],
) -> CommandResult<Option<PathBuf>> {
    if let Some(root) = state.selected_root() {
        return Ok(Some(root));
    }
    let Some(root) = candidates
        .first()
        .map(|candidate| candidate.game_root.clone())
    else {
        return Ok(None);
    };
    state.save_selected_root(Some(root.clone()))?;
    Ok(Some(root))
}

pub fn next_operation_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_OPERATION.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{}-{nanos:x}-{sequence:x}", std::process::id())
}

pub fn read_session(path: impl AsRef<Path>) -> CommandResult<DesktopSession> {
    let path = path.as_ref();
    if !path.exists() {
        return Ok(DesktopSession::default());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

/// Desktop-owned state uses create-new temporary files and an atomic same-volume
/// rename. A torn session or manifest cache is never mistaken for valid state.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> CommandResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| crate::error::CommandError::new("io-error", "state path has no parent"))?;
    fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT_OPERATION.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> CommandResult<()> {
        let bytes = serde_json::to_vec_pretty(value)?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::rename(source, destination)
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> std::io::Result<()> {
    // Windows rename cannot replace an existing file. Keeping the previous file
    // until the new file is fully synced avoids exposing partial JSON. The local
    // store uses the same MoveFileEx strategy for its authoritative state.
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both buffers are NUL terminated and outlive this call.
    let result = unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
