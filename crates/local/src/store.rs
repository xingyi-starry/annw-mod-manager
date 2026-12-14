use crate::error::{IoResultExt, LocalError, Result};
use crate::ledger::{InstalledMod, InstalledRuntime};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Overrides the registry host. Only an HTTPS origin is accepted by the downloader.
    pub api_host: Option<String>,
    /// UI language BCP-47 tag. `None` lets the UI follow the operating system.
    pub language: Option<String>,
    pub check_app_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            api_host: None,
            language: None,
            check_app_updates: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MetadataCache {
    /// The exact index document which has already passed core signature/schema validation.
    pub index_json: String,
    pub minisig: String,
    pub etag: Option<String>,
    pub generation: u64,
    pub verified_at: time::OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceKey(String);

impl InstanceKey {
    pub fn for_game_root(game_root: &Path) -> Self {
        let normalized = if fs::metadata(game_root).is_ok_and(|metadata| metadata.is_dir()) {
            fs::canonicalize(game_root).unwrap_or_else(|_| game_root.to_path_buf())
        } else {
            game_root.to_path_buf()
        };
        let text = normalized.to_string_lossy().replace('/', "\\");
        let text = text.trim_end_matches('\\').to_owned();
        // Do not turn a root such as C:\ into the empty string.
        let text = if text.is_empty() {
            normalized.to_string_lossy().into_owned()
        } else {
            text
        };
        #[cfg(windows)]
        let text = text.to_lowercase();
        let digest = Sha256::digest(text.as_bytes());
        Self(hex::encode(digest))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileBackup {
    pub id: String,
    pub relative_path: String,
    pub owner_mod_id: String,
    /// Ledger owner whose bytes were backed up, `None` for an unmanaged pre-existing file.
    #[serde(default)]
    pub previous_mod_id: Option<String>,
    pub existed: bool,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    /// Relative to the instance directory. Kept until its overwriting mod is removed.
    pub backup_file: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstanceState {
    pub schema_version: u32,
    pub game_root: PathBuf,
    pub installed_mods: BTreeMap<String, InstalledMod>,
    pub runtime: Option<InstalledRuntime>,
    /// One entry per mod/path overwrite. Current files are never stored in this list.
    #[serde(default)]
    pub overwrite_history: Vec<FileBackup>,
}

impl InstanceState {
    pub fn new(game_root: PathBuf) -> Self {
        Self {
            schema_version: 1,
            game_root,
            installed_mods: BTreeMap::new(),
            runtime: None,
            overwrite_history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StorePaths {
    pub root: PathBuf,
    pub settings: PathBuf,
    pub metadata: PathBuf,
    pub artifacts: PathBuf,
    pub instances: PathBuf,
    pub transactions: PathBuf,
}

#[derive(Debug, Clone)]
pub struct LocalStore {
    paths: StorePaths,
}

impl LocalStore {
    pub fn bootstrap(data_root: impl Into<PathBuf>) -> Result<Self> {
        let root = data_root.into();
        let paths = StorePaths {
            settings: root.join("settings.json"),
            metadata: root.join("cache").join("metadata"),
            artifacts: root.join("cache").join("artifacts").join("sha256"),
            instances: root.join("instances"),
            transactions: root.join("transactions"),
            root,
        };
        for directory in [
            &paths.root,
            &paths.metadata,
            &paths.artifacts,
            &paths.instances,
            &paths.transactions,
        ] {
            fs::create_dir_all(directory).at(directory)?;
        }
        let store = Self { paths };
        if !store.paths.settings.exists() {
            store.save_settings(&Settings::default())?;
        } else {
            // Parse eagerly so a corrupt configuration never gets silently reset.
            store.settings()?;
        }
        Ok(store)
    }

    #[cfg(windows)]
    pub fn bootstrap_default() -> Result<Self> {
        let root = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| {
                LocalError::InvalidSetting("LOCALAPPDATA is not set; inject a data root".into())
            })?;
        Self::bootstrap(root.join("annw-mod-manager"))
    }

    #[cfg(not(windows))]
    pub fn bootstrap_default() -> Result<Self> {
        let root = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| {
                LocalError::InvalidSetting("no local data directory available".into())
            })?;
        Self::bootstrap(root.join("annw-mod-manager"))
    }

    pub fn paths(&self) -> &StorePaths {
        &self.paths
    }

    pub fn settings(&self) -> Result<Settings> {
        read_json(&self.paths.settings)
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        if let Some(host) = &settings.api_host {
            let parsed = url::Url::parse(host)
                .map_err(|e| LocalError::InvalidSetting(format!("api_host: {e}")))?;
            if parsed.scheme() != "https"
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                return Err(LocalError::InvalidSetting(
                    "api_host must be a credential-free HTTPS origin".into(),
                ));
            }
        }
        if settings
            .language
            .as_deref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(LocalError::InvalidSetting(
                "language cannot be empty".into(),
            ));
        }
        write_json(&self.paths.settings, settings)
    }

    pub fn update_settings(&self, update: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let mut settings = self.settings()?;
        update(&mut settings);
        self.save_settings(&settings)?;
        Ok(settings)
    }

    pub fn metadata_cache(&self) -> Result<Option<MetadataCache>> {
        let path = self.paths.metadata.join("current.json");
        if !path.exists() {
            return Ok(None);
        }
        read_json(&path).map(Some)
    }

    pub fn save_verified_metadata(&self, cache: &MetadataCache) -> Result<()> {
        if cache.index_json.trim().is_empty() || cache.minisig.trim().is_empty() {
            return Err(LocalError::InvalidSetting(
                "only non-empty verified metadata and signatures may be cached".into(),
            ));
        }
        serde_json::from_str::<serde_json::Value>(&cache.index_json).map_err(|source| {
            LocalError::Json {
                path: self.paths.metadata.join("current.json"),
                source,
            }
        })?;
        write_json(&self.paths.metadata.join("current.json"), cache)
    }

    pub fn clear_metadata_cache(&self) -> Result<()> {
        remove_if_exists(&self.paths.metadata.join("current.json"))
    }

    pub fn instance_key(&self, game_root: &Path) -> InstanceKey {
        InstanceKey::for_game_root(game_root)
    }

    pub fn instance_dir(&self, key: &InstanceKey) -> PathBuf {
        self.paths.instances.join(key.as_str())
    }

    pub fn state_path(&self, key: &InstanceKey) -> PathBuf {
        self.instance_dir(key).join("state.json")
    }

    pub fn load_instance(&self, key: &InstanceKey) -> Result<Option<InstanceState>> {
        let path = self.state_path(key);
        if !path.exists() {
            return Ok(None);
        }
        let state: InstanceState = read_json(&path)?;
        if state.schema_version != 1 {
            return Err(LocalError::Transaction(format!(
                "unsupported instance schema {}",
                state.schema_version
            )));
        }
        Ok(Some(state))
    }

    pub fn save_instance(&self, key: &InstanceKey, state: &InstanceState) -> Result<()> {
        fs::create_dir_all(self.instance_dir(key)).at(self.instance_dir(key))?;
        write_json(&self.state_path(key), state)
    }

    pub fn artifact_path(&self, sha256: &str) -> Result<PathBuf> {
        validate_sha256(sha256)?;
        Ok(self.paths.artifacts.join(sha256.to_ascii_lowercase()))
    }

    pub fn artifact(&self, sha256: &str) -> Result<Option<PathBuf>> {
        let path = self.artifact_path(sha256)?;
        if !path.is_file() {
            return Ok(None);
        }
        // A cache hit is trusted only after checking the bytes. Accidental/corrupt files
        // must not bypass verification merely because their filename is a digest.
        let actual = hash_file(&path)?;
        if actual != sha256.to_ascii_lowercase() {
            fs::remove_file(&path).at(&path)?;
            return Ok(None);
        }
        Ok(Some(path))
    }

    pub fn import_artifact(&self, source: &Path, expected_sha256: &str) -> Result<PathBuf> {
        validate_sha256(expected_sha256)?;
        let actual = hash_file(source)?;
        if actual != expected_sha256.to_ascii_lowercase() {
            return Err(LocalError::DigestMismatch {
                path: source.to_path_buf(),
                expected: expected_sha256.into(),
                actual,
            });
        }
        let destination = self.artifact_path(&actual)?;
        if destination.exists() && self.artifact(&actual)?.is_some() {
            return Ok(destination);
        }
        let temporary = destination.with_extension(format!("import-{}.part", unique_suffix()));
        let result = (|| -> Result<()> {
            fs::copy(source, &temporary).at(&temporary)?;
            let copied_hash = hash_file(&temporary)?;
            if copied_hash != actual {
                return Err(LocalError::DigestMismatch {
                    path: temporary.clone(),
                    expected: actual,
                    actual: copied_hash,
                });
            }
            OpenOptions::new()
                .write(true)
                .open(&temporary)
                .at(&temporary)?
                .sync_all()
                .at(&temporary)?;
            replace_file(&temporary, &destination)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map(|()| destination)
    }

    pub fn transaction_dir(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(LocalError::Transaction("invalid transaction id".into()));
        }
        Ok(self.paths.transactions.join(id).join("backups"))
    }
}

pub(crate) fn validate_sha256(value: &str) -> Result<()> {
    if value.len() != 64
        || !value.bytes().all(|b| b.is_ascii_hexdigit())
        || value.bytes().any(|b| b.is_ascii_uppercase())
    {
        return Err(LocalError::InvalidSetting(
            "SHA-256 must be exactly 64 lowercase hexadecimal characters".into(),
        ));
    }
    Ok(())
}

pub(crate) fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).at(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).at(path)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let file = File::open(path).at(path)?;
    serde_json::from_reader(file).map_err(|source| LocalError::Json {
        path: path.to_path_buf(),
        source,
    })
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| LocalError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    atomic_write(path, &bytes)
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| LocalError::Transaction(format!("{} has no parent", path.display())))?;
    fs::create_dir_all(parent).at(parent)?;
    let temporary = parent.join(format!(".{}.{}.tmp", unique_suffix(), std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .at(&temporary)?;
        file.write_all(bytes).at(&temporary)?;
        file.sync_all().at(&temporary)?;
        drop(file);
        replace_file(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(not(windows))]
pub(crate) fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    fs::rename(source, destination).at(destination)
}

#[cfg(windows)]
pub(crate) fn replace_file(source: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let source_wide: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination_wide: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both NUL-terminated buffers remain alive for the duration of this call.
    let ok = unsafe {
        MoveFileExW(
            source_wide.as_ptr(),
            destination_wide.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error()).at(destination);
    }
    Ok(())
}

pub(crate) fn remove_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(LocalError::Io {
            path: path.to_path_buf(),
            source: e,
        }),
    }
}

pub(crate) fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{counter:x}")
}
