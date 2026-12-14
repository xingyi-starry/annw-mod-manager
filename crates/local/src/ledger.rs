use crate::error::{LocalError, Result};
use crate::package::ExpectedFile;
use crate::paths::safe_existing_ledger_target;
use crate::store::hash_file;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InstalledMod {
    pub mod_id: String,
    pub version: String,
    pub manifest_sha256: String,
    pub archive_sha256: String,
    /// install path -> expected bytes. The complete set is required for adoption and health.
    pub expected_files: BTreeMap<String, ExpectedFile>,
    pub installed_at: time::OffsetDateTime,
    #[serde(default)]
    pub exclusive_directories: Vec<String>,
}

// Older receipts contain an installation-source label. Consume it only at the
// storage boundary; it is not part of current state or deployment decisions.
impl<'de> Deserialize<'de> for InstalledMod {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Record {
            mod_id: String,
            version: String,
            manifest_sha256: String,
            archive_sha256: String,
            expected_files: BTreeMap<String, ExpectedFile>,
            installed_at: time::OffsetDateTime,
            #[serde(default)]
            exclusive_directories: Vec<String>,
            #[serde(default, rename = "ownership")]
            _legacy_source: Option<serde::de::IgnoredAny>,
        }
        let record = Record::deserialize(deserializer)?;
        Ok(Self {
            mod_id: record.mod_id,
            version: record.version,
            manifest_sha256: record.manifest_sha256,
            archive_sha256: record.archive_sha256,
            expected_files: record.expected_files,
            installed_at: record.installed_at,
            exclusive_directories: record.exclusive_directories,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InstalledRuntime {
    pub runtime_id: String,
    pub version: String,
    pub manifest_sha256: String,
    pub archive_sha256: String,
    pub expected_files: BTreeMap<String, ExpectedFile>,
    pub installed_at: time::OffsetDateTime,
}

#[derive(Debug, Clone)]
pub struct RegisteredVersion {
    /// Immutable, registry-verified manifest and the exact verified document hash.
    /// Structured rules are retained for the post-adoption final safety gate.
    pub manifest: annw_mod_core::ModManifest,
    pub manifest_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum FileHealth {
    Healthy,
    Missing,
    Modified {
        expected: String,
        actual: String,
    },
    /// A currently registered package owns different bytes at this path. This is not
    /// collapsed into "modified" because uninstall/restore behavior differs.
    Conflicting {
        expected: String,
        actual: String,
        conflicting_mods: Vec<String>,
    },
    Unsafe {
        reason: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModHealth {
    pub mod_id: String,
    pub files: BTreeMap<String, FileHealth>,
}

impl ModHealth {
    pub fn is_healthy(&self) -> bool {
        self.files
            .values()
            .all(|h| matches!(h, FileHealth::Healthy))
    }

    pub fn modified(&self) -> Vec<&str> {
        paths_with(&self.files, |health| {
            matches!(health, FileHealth::Modified { .. })
        })
    }

    pub fn missing(&self) -> Vec<&str> {
        paths_with(&self.files, |health| matches!(health, FileHealth::Missing))
    }

    pub fn conflicting(&self) -> Vec<&str> {
        paths_with(&self.files, |health| {
            matches!(health, FileHealth::Conflicting { .. })
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeHealth {
    pub files: BTreeMap<String, FileHealth>,
}

impl RuntimeHealth {
    pub fn is_healthy(&self) -> bool {
        self.files
            .values()
            .all(|health| matches!(health, FileHealth::Healthy))
    }
}

fn paths_with(
    files: &BTreeMap<String, FileHealth>,
    predicate: impl Fn(&FileHealth) -> bool,
) -> Vec<&str> {
    files
        .iter()
        .filter(|(_, health)| predicate(health))
        .map(|(path, _)| path.as_str())
        .collect()
}

/// Strict adoption never edits the game. Every declared file must match every
/// registered version candidate, at least one file must identify this mod (generic
/// shared files are not evidence), and exactly one immutable version may survive.
pub fn adopt_manual_installation(
    game_root: &Path,
    manifest: &annw_mod_core::ModManifest,
    manifest_sha256: String,
    registered_versions: &[RegisteredVersion],
) -> Result<InstalledMod> {
    let mod_id = manifest.mod_metadata.id.as_str();
    if registered_versions.is_empty() {
        return Err(adoption_error(mod_id, "no registered versions"));
    }
    let requested = crate::package::PackageManifest::from_mod(manifest, manifest_sha256.clone())?;
    let root = crate::secure::GameRootDir::open(game_root)?;
    let mut matches = Vec::new();
    let mut saw_partial = false;
    for candidate in registered_versions {
        if candidate.manifest.mod_metadata.id != manifest.mod_metadata.id {
            return Err(adoption_error(
                mod_id,
                "registered candidate belongs to a different mod id",
            ));
        }
        let package = crate::package::PackageManifest::from_mod(
            &candidate.manifest,
            candidate.manifest_sha256.clone(),
        )?;
        if package.files.is_empty() {
            saw_partial = true;
            continue;
        }
        if !package.files.iter().any(|file| file.identity) {
            return Err(adoption_error(
                mod_id,
                "generic shared files cannot establish mod identity",
            ));
        }
        let mut all_match = true;
        for file in &package.files {
            let Some(file_handle) = root.open_optional(&file.install_path)? else {
                all_match = false;
                saw_partial = true;
                break;
            };
            let snapshot = crate::secure::hash_open_file(&file_handle)?;
            if snapshot.sha256 != file.sha256 || snapshot.size != file.size {
                all_match = false;
                saw_partial = true;
                break;
            }
        }
        if all_match {
            matches.push((candidate, package));
        }
    }
    if matches.len() != 1 {
        return Err(adoption_error(
            mod_id,
            if matches.is_empty() {
                if saw_partial {
                    "missing, modified or only partially matching files"
                } else {
                    "no complete exact hash match"
                }
            } else {
                "multiple registered versions match; refusing to guess"
            },
        ));
    }
    let (selected, package) = matches.remove(0);
    // Files matching alone does not allow a different set of rules to be adopted.
    if &selected.manifest != manifest || selected.manifest_sha256 != manifest_sha256 {
        return Err(adoption_error(
            mod_id,
            "selected file bytes match, but the selected immutable manifest or hash differs",
        ));
    }
    let expected_files = package
        .files
        .iter()
        .map(|file| (file.install_path.clone(), file.clone()))
        .collect::<BTreeMap<_, _>>();
    if expected_files.len() != requested.files.len() {
        return Err(adoption_error(mod_id, "duplicate install path"));
    }
    Ok(InstalledMod {
        mod_id: mod_id.into(),
        version: selected.manifest.mod_metadata.version.to_string(),
        manifest_sha256: selected.manifest_sha256.clone(),
        archive_sha256: selected.manifest.artifact.sha256.to_string(),
        expected_files,
        installed_at: time::OffsetDateTime::now_utc(),
        exclusive_directories: selected.manifest.exclusive_directories.clone(),
    })
}
pub fn check_mod_health(
    game_root: &Path,
    installed: &InstalledMod,
    all_installed: &BTreeMap<String, InstalledMod>,
) -> ModHealth {
    let mut files = BTreeMap::new();
    for (relative, expected) in &installed.expected_files {
        let health = file_health(
            game_root,
            relative,
            expected,
            &installed.mod_id,
            all_installed,
        );
        files.insert(relative.clone(), health);
    }
    ModHealth {
        mod_id: installed.mod_id.clone(),
        files,
    }
}

pub fn check_runtime_health(game_root: &Path, runtime: &InstalledRuntime) -> RuntimeHealth {
    let files = runtime
        .expected_files
        .iter()
        .map(|(relative, expected)| {
            (
                relative.clone(),
                file_health(
                    game_root,
                    relative,
                    expected,
                    &runtime.runtime_id,
                    &BTreeMap::new(),
                ),
            )
        })
        .collect();
    RuntimeHealth { files }
}

fn file_health(
    game_root: &Path,
    relative: &str,
    expected: &ExpectedFile,
    owner: &str,
    all_installed: &BTreeMap<String, InstalledMod>,
) -> FileHealth {
    let path = match safe_existing_ledger_target(game_root, relative) {
        Ok(path) => path,
        Err(error) => {
            return FileHealth::Unsafe {
                reason: error.to_string(),
            }
        }
    };
    let metadata = match fs::metadata(&path) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return FileHealth::Missing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return FileHealth::Missing,
        Err(error) => {
            return FileHealth::Unsafe {
                reason: error.to_string(),
            }
        }
    };
    let actual = match hash_file(&path) {
        Ok(hash) if metadata.len() == expected.size => hash,
        Ok(hash) => hash,
        Err(error) => {
            return FileHealth::Unsafe {
                reason: error.to_string(),
            }
        }
    };
    if actual == expected.sha256 && metadata.len() == expected.size {
        return FileHealth::Healthy;
    }
    let conflicting_mods = all_installed
        .iter()
        .filter(|(id, installed)| {
            id.as_str() != owner
                && installed
                    .expected_files
                    .get(relative)
                    .is_some_and(|file| file.sha256 == actual && file.size == metadata.len())
        })
        .map(|(id, _)| id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    if conflicting_mods.is_empty() {
        FileHealth::Modified {
            expected: expected.sha256.clone(),
            actual,
        }
    } else {
        FileHealth::Conflicting {
            expected: expected.sha256.clone(),
            actual,
            conflicting_mods,
        }
    }
}

fn adoption_error(mod_id: &str, reason: &str) -> LocalError {
    LocalError::AdoptionRejected {
        mod_id: mod_id.into(),
        reason: reason.into(),
    }
}
