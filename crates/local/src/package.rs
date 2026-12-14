use crate::error::{LocalError, Result};
use crate::paths::{is_allowed_install_path, normalize_relative_path};
use crate::secure::{AccessIntent, GameRootDir, VerifiedPayload};
use crate::store::{hash_file, validate_sha256};
use annw_mod_core::archive::verify_zip_archive_to_temp_with_ignored;
use annw_mod_core::{ArchiveLimits, Artifact, ModManifest, RuntimeManifest, VerifiedTempArchive};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type PackageLimits = ArchiveLimits;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    Mod,
    Runtime,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpectedFile {
    pub archive_path: String,
    pub install_path: String,
    pub size: u64,
    pub sha256: String,
    /// Generic shared files alone can never identify a manually installed mod.
    pub identity: bool,
}

/// Structured manifest constraint preserved in the local ledger. It is parsed
/// and range-checked again at deployment, never reduced to display-only text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VersionedRule {
    pub mod_id: String,
    pub version_range: String,
    // Read legacy receipts, but never write a conditional dependency.
    #[serde(default, skip_serializing)]
    pub optional: bool,
}

impl VersionedRule {
    pub(crate) fn validate(&self) -> Result<()> {
        let dependency = annw_mod_core::ModDependency {
            mod_id: self
                .mod_id
                .parse()
                .map_err(|error: annw_mod_core::CoreError| LocalError::Core(error.to_string()))?,
            version: self
                .version_range
                .parse()
                .map_err(|error: annw_mod_core::CoreError| LocalError::Core(error.to_string()))?,
            optional: self.optional,
        };
        dependency
            .validate()
            .map_err(|error| LocalError::Core(error.to_string()))?;
        Ok(())
    }

    pub(crate) fn matches(&self, version: &str) -> Result<bool> {
        let range = self
            .version_range
            .parse::<annw_mod_core::VersionRange>()
            .map_err(|error| LocalError::Core(error.to_string()))?;
        let version = version
            .parse::<annw_mod_core::PackageVersion>()
            .map_err(|error| LocalError::Core(error.to_string()))?;
        Ok(range.matches(&version))
    }
}

#[derive(Debug, Clone)]
pub struct PackageManifest {
    pub package_id: String,
    pub version: String,
    pub kind: PackageKind,
    pub manifest_sha256: String,
    pub artifact: Artifact,
    pub files: Vec<ExpectedFile>,
    pub exclusive_directories: Vec<String>,
    pub ignored_archive_entries: Vec<String>,
    pub compatible_assembly_sha256: Vec<String>,
    pub dependency_summary: Vec<String>,
    pub conflict_summary: Vec<String>,
    pub dependencies: Vec<VersionedRule>,
    pub conflicts: Vec<VersionedRule>,
    pub runtime_version_requirement: Option<String>,
    pub plugin_guids: Vec<String>,
}

impl PackageManifest {
    pub fn from_mod(manifest: &ModManifest, manifest_sha256: String) -> Result<Self> {
        validate_sha256(&manifest_sha256)?;
        manifest
            .validate()
            .map_err(|e| LocalError::Core(e.to_string()))?;
        let id = manifest.mod_metadata.id.as_str();
        let files = manifest
            .files
            .iter()
            .map(|file| ExpectedFile {
                archive_path: file.archive_path.clone(),
                install_path: normalize_relative_path(&file.install_path)
                    .unwrap_or_else(|_| file.install_path.clone()),
                size: file.size,
                sha256: file.sha256.to_string(),
                identity: is_identity_file(id, &file.install_path),
            })
            .collect();
        Ok(Self {
            package_id: id.to_string(),
            version: manifest.mod_metadata.version.to_string(),
            kind: PackageKind::Mod,
            manifest_sha256,
            artifact: manifest.artifact.clone(),
            files,
            exclusive_directories: manifest.exclusive_directories.clone(),
            ignored_archive_entries: Vec::new(),
            compatible_assembly_sha256: manifest
                .game
                .assembly_sha256
                .iter()
                .map(ToString::to_string)
                .collect(),
            dependency_summary: manifest
                .dependencies
                .iter()
                .map(|rule| format!("{} {}", rule.mod_id, rule.version))
                .collect(),
            conflict_summary: manifest
                .conflicts
                .iter()
                .map(|rule| format!("{} {}", rule.mod_id, rule.version))
                .collect(),
            dependencies: manifest
                .dependencies
                .iter()
                .map(|rule| VersionedRule {
                    mod_id: rule.mod_id.to_string(),
                    version_range: rule.version.to_string(),
                    optional: rule.optional,
                })
                .collect(),
            conflicts: manifest
                .conflicts
                .iter()
                .map(|rule| VersionedRule {
                    mod_id: rule.mod_id.to_string(),
                    version_range: rule.version.to_string(),
                    optional: false,
                })
                .collect(),
            runtime_version_requirement: manifest
                .runtime
                .as_ref()
                .map(|runtime| runtime.bepinex_version.to_string()),
            plugin_guids: manifest.plugin_guids.clone(),
        })
    }

    pub fn from_runtime(manifest: &RuntimeManifest, manifest_sha256: String) -> Result<Self> {
        validate_sha256(&manifest_sha256)?;
        manifest
            .validate()
            .map_err(|e| LocalError::Core(e.to_string()))?;
        Ok(Self {
            package_id: manifest.runtime.id.clone(),
            version: manifest.runtime.version.to_string(),
            kind: PackageKind::Runtime,
            manifest_sha256,
            artifact: manifest.artifact.clone(),
            files: manifest
                .files
                .iter()
                .map(|file| ExpectedFile {
                    archive_path: file.archive_path.clone(),
                    install_path: file.install_path.clone(),
                    size: file.size,
                    sha256: file.sha256.to_string(),
                    identity: true,
                })
                .collect(),
            exclusive_directories: Vec::new(),
            ignored_archive_entries: manifest.ignored_archive_entries.clone(),
            compatible_assembly_sha256: manifest
                .game
                .assembly_sha256
                .iter()
                .map(ToString::to_string)
                .collect(),
            dependency_summary: Vec::new(),
            conflict_summary: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            runtime_version_requirement: None,
            plugin_guids: Vec::new(),
        })
    }

    fn validate_local_contract(&self) -> Result<()> {
        if self.files.is_empty() {
            return Err(LocalError::MissingStagedFile(PathBuf::from(
                "empty payload",
            )));
        }
        if self
            .files
            .iter()
            .any(|file| !is_allowed_install_path(&file.install_path, self.kind))
        {
            return Err(LocalError::Core(format!(
                "{} has files outside its allowed install roots",
                self.package_id
            )));
        }
        for file in &self.files {
            validate_sha256(&file.sha256)?;
        }
        for rule in self.dependencies.iter().chain(&self.conflicts) {
            rule.validate()?;
        }
        match self.kind {
            PackageKind::Mod => self
                .version
                .parse::<annw_mod_core::PackageVersion>()
                .map_err(|error| LocalError::Core(error.to_string()))
                .map(|_| ())?,
            PackageKind::Runtime => self
                .version
                .parse::<annw_mod_core::RuntimeVersion>()
                .map_err(|error| LocalError::Core(error.to_string()))
                .map(|_| ())?,
        }
        if let Some(requirement) = &self.runtime_version_requirement {
            requirement
                .parse::<annw_mod_core::RuntimeVersionRange>()
                .map_err(|error| LocalError::Core(error.to_string()))?;
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct PreparedPackage {
    manifest: PackageManifest,
    // Owns the core-verified temporary tree for as long as open payload handles live.
    _extracted: VerifiedTempArchive,
    payloads: BTreeMap<String, VerifiedPayload>,
}

impl PreparedPackage {
    pub fn open(
        archive: &Path,
        manifest: PackageManifest,
        limits: &PackageLimits,
        temporary_parent: &Path,
    ) -> Result<Self> {
        manifest.validate_local_contract()?;
        let actual = hash_file(archive)?;
        if actual != manifest.artifact.sha256.to_string() {
            return Err(LocalError::DigestMismatch {
                path: archive.to_path_buf(),
                expected: manifest.artifact.sha256.to_string(),
                actual,
            });
        }
        let length = std::fs::metadata(archive)
            .map_err(|source| LocalError::Io {
                path: archive.to_path_buf(),
                source,
            })?
            .len();
        if length != manifest.artifact.size {
            return Err(LocalError::SizeMismatch {
                path: archive.to_path_buf(),
                expected: manifest.artifact.size,
                actual: length,
            });
        }
        let payload: Vec<annw_mod_core::PayloadFile> = manifest
            .files
            .iter()
            .map(|file| -> Result<_> {
                Ok(annw_mod_core::PayloadFile {
                    archive_path: file.archive_path.clone(),
                    install_path: file.install_path.clone(),
                    size: file.size,
                    sha256: file
                        .sha256
                        .parse()
                        .map_err(|e: annw_mod_core::CoreError| LocalError::Core(e.to_string()))?,
                })
            })
            .collect::<Result<_>>()?;
        let extracted = verify_zip_archive_to_temp_with_ignored(
            archive,
            &manifest.artifact,
            &payload,
            &manifest.ignored_archive_entries,
            limits,
            temporary_parent,
        )
        .map_err(|e| LocalError::Core(e.to_string()))?;
        // Open each regular payload through the nofollow directory capability and
        // retain that exact handle. Deployment never reopens staged pathnames.
        let root = GameRootDir::open(extracted.path())?;
        let mut payloads = BTreeMap::new();
        for file in &manifest.files {
            let target = root.target(&file.install_path, false)?;
            let handle = target
                .open_existing(AccessIntent::Read)?
                .ok_or_else(|| LocalError::MissingStagedFile(PathBuf::from(&file.install_path)))?;
            payloads.insert(
                file.install_path.clone(),
                VerifiedPayload::new(handle, file.sha256.clone(), file.size, &file.install_path)?,
            );
        }
        Ok(Self {
            manifest,
            _extracted: extracted,
            payloads,
        })
    }

    pub fn manifest(&self) -> &PackageManifest {
        &self.manifest
    }
    pub fn extracted_root(&self) -> &Path {
        self._extracted.path()
    }

    pub fn staged_file(&self, file: &ExpectedFile) -> PathBuf {
        self._extracted.path().join(
            file.install_path
                .replace('/', std::path::MAIN_SEPARATOR_STR),
        )
    }

    pub(crate) fn payload(&self, relative: &str) -> Result<VerifiedPayload> {
        self.payloads
            .get(relative)
            .ok_or_else(|| LocalError::MissingStagedFile(PathBuf::from(relative)))?
            .try_clone()
    }
}

fn is_identity_file(mod_id: &str, install_path: &str) -> bool {
    let lowercase = install_path.to_ascii_lowercase();
    let id = mod_id.to_ascii_lowercase();
    if !lowercase.starts_with("bepinex/plugins/") && !lowercase.starts_with("bepinex/patchers/") {
        return false;
    }
    lowercase.split('/').any(|component| {
        component == id
            || component.strip_suffix(".dll").is_some_and(|stem| {
                stem == id || stem.replace(['.', '-', '_'], "") == id.replace(['.', '-', '_'], "")
            })
    })
}
