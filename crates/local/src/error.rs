use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LocalError {
    #[error("I/O failed at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("JSON failed at {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("invalid setting: {0}")]
    InvalidSetting(String),
    #[error("invalid game root {path}: {reason}")]
    InvalidGameRoot { path: PathBuf, reason: String },
    #[error("unsafe or unsupported path {path}: {reason}")]
    UnsafePath { path: PathBuf, reason: String },
    #[error("invalid archive {path}: {reason}")]
    InvalidArchive { path: PathBuf, reason: String },
    #[error("missing staged file: {0}")]
    MissingStagedFile(PathBuf),
    #[error("file digest mismatch for {path}: expected {expected}, got {actual}")]
    DigestMismatch {
        path: PathBuf,
        expected: String,
        actual: String,
    },
    #[error("file size mismatch for {path}: expected {expected}, got {actual}")]
    SizeMismatch {
        path: PathBuf,
        expected: u64,
        actual: u64,
    },
    #[error("artifact download failed for {hash}: {attempts}")]
    ArtifactDownload { hash: String, attempts: String },
    #[error("artifact {0} is not cached")]
    ArtifactNotCached(String),
    #[error("download URL is not acceptable: {0}")]
    InvalidDownloadUrl(String),
    #[error("another change is already active for this game")]
    ChangeLocked,
    #[error("no prepared change found: {0}")]
    TransactionNotFound(String),
    #[error("rollback incomplete: {reason}; transaction backups retained at {backups}")]
    RollbackIncomplete { reason: String, backups: PathBuf },
    #[error("transaction cannot commit: {0}")]
    Transaction(String),
    #[error("mod {0} is already installed")]
    AlreadyInstalled(String),
    #[error("mod {0} is not installed")]
    ModNotInstalled(String),
    #[error("the BepInEx runtime is not installed")]
    RuntimeNotInstalled,
    #[error("deployment contains conflicting hashes for {paths:?}; pass allow_overwrite to replace them")]
    Conflict { paths: Vec<String> },
    #[error("manual installation of {mod_id} is not uniquely adoptable: {reason}")]
    AdoptionRejected { mod_id: String, reason: String },
    #[error("dependency resolution failed: {0}")]
    Dependency(String),
    #[error("registry access failed: {0}")]
    Registry(String),
    #[error("core integration failed: {0}")]
    Core(String),
}

pub type Result<T, E = LocalError> = std::result::Result<T, E>;

pub(crate) trait IoResultExt<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T>;
}

impl<T> IoResultExt<T> for std::io::Result<T> {
    fn at(self, path: impl Into<PathBuf>) -> Result<T> {
        self.map_err(|source| LocalError::Io {
            path: path.into(),
            source,
        })
    }
}
