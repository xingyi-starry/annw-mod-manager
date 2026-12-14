use annw_mod_core::{CoreError, ErrorKind};
use annw_mod_local::LocalError;
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub message: String,
    pub code: String,
}

impl CommandError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }

    pub fn integrity(message: impl Into<String>) -> Self {
        Self::new("integrity-verification-failed", message)
    }

    pub fn signature(message: impl Into<String>) -> Self {
        Self::new("signature-invalid", message)
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<std::io::Error> for CommandError {
    fn from(error: std::io::Error) -> Self {
        Self::new("io-error", error.to_string())
    }
}

impl From<serde_json::Error> for CommandError {
    fn from(error: serde_json::Error) -> Self {
        Self::new("invalid-local-state", error.to_string())
    }
}

impl From<CoreError> for CommandError {
    fn from(error: CoreError) -> Self {
        let code = match error.kind() {
            ErrorKind::SignatureMalformed
            | ErrorKind::SignatureKeyMismatch
            | ErrorKind::SignatureInvalid => "signature-invalid",
            ErrorKind::InvalidHash
            | ErrorKind::ManifestHashMismatch
            | ErrorKind::ArtifactHashMismatch
            | ErrorKind::ArtifactSizeMismatch
            | ErrorKind::PayloadHashMismatch
            | ErrorKind::PayloadSizeMismatch
            | ErrorKind::ArchiveMalformed => "integrity-verification-failed",
            ErrorKind::GenerationRollback => "registry-generation-rollback",
            ErrorKind::MissingMod => "mod-not-found",
            ErrorKind::MissingVersion => "version-not-found",
            ErrorKind::MissingDependency
            | ErrorKind::OptionalDependencyMissing
            | ErrorKind::DependencyConflict
            | ErrorKind::DependencyCycle
            | ErrorKind::ResolutionImpossible => "dependency-resolution-failed",
            ErrorKind::Http => "registry-unavailable",
            ErrorKind::InvalidUrl | ErrorKind::InsecureUrl => "invalid-url",
            _ => "registry-validation-failed",
        };
        Self::new(code, error.to_string())
    }
}

impl From<LocalError> for CommandError {
    fn from(error: LocalError) -> Self {
        let code = match &error {
            LocalError::DigestMismatch { .. }
            | LocalError::SizeMismatch { .. }
            | LocalError::InvalidArchive { .. }
            | LocalError::MissingStagedFile(_) => "integrity-verification-failed",
            LocalError::ArtifactDownload { attempts, .. }
                if attempts.contains("DigestMismatch")
                    || attempts.to_ascii_lowercase().contains("digest") =>
            {
                "integrity-verification-failed"
            }
            LocalError::ArtifactDownload { .. } => "download-failed",
            LocalError::ArtifactNotCached(_) => "artifact-not-cached",
            LocalError::InvalidDownloadUrl(_) => "invalid-url",
            LocalError::ChangeLocked => "operation-in-progress",
            LocalError::ModNotInstalled(_) => "not-installed",
            LocalError::AlreadyInstalled(_) => "already-installed",
            LocalError::Conflict { .. } => "conflict-not-acknowledged",
            LocalError::InvalidGameRoot { .. } => "invalid-game-root",
            LocalError::UnsafePath { .. } => "unsafe-path",
            LocalError::InvalidSetting(_) => "invalid-settings",
            LocalError::AdoptionRejected { .. } => "adoption-rejected",
            LocalError::Core(message)
                if message.to_ascii_lowercase().contains("hash")
                    || message.to_ascii_lowercase().contains("digest") =>
            {
                "integrity-verification-failed"
            }
            _ => "local-operation-failed",
        };
        Self::new(code, error.to_string())
    }
}

pub type CommandResult<T> = Result<T, CommandError>;
