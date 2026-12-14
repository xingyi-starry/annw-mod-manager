use crate::artifact::{
    download_artifact, ArtifactDownload, ArtifactFetcher, DownloadProgress, HttpArtifactFetcher,
};
use crate::discovery::manually_validate_game_root;
use crate::error::{IoResultExt, LocalError, Result};
use crate::ledger::{
    adopt_manual_installation, check_mod_health, check_runtime_health, InstalledMod,
    InstalledRuntime, ModHealth, RegisteredVersion, RuntimeHealth,
};
pub use crate::package::PackageKind;
use crate::package::{
    ExpectedFile, PackageLimits, PackageManifest, PreparedPackage, VersionedRule,
};
use crate::paths::{collision_key, normalize_relative_path, safe_target};
use crate::secure::{GameRootDir, Snapshot, VerifiedPayload};
use crate::store::{
    atomic_write, hash_file, read_json, remove_if_exists, unique_suffix, write_json, FileBackup,
    InstanceKey, InstanceState, LocalStore, MetadataCache, Settings,
};
use crate::transaction::{GameChangeLock, Transaction};
use annw_mod_core::{ModManifest, RuntimeManifest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeploymentOptions {
    /// Different existing bytes require an explicit decision. The previous bytes are
    /// still backed up and shown in the impact list before any replacement occurs.
    pub allow_overwrite: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactKind {
    Install,
    Remove,
    Overwrite,
    Shared,
    Unchanged,
    Restore,
    RemoveUnknownExclusive,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeploymentImpact {
    pub package_id: String,
    pub relative_path: String,
    pub absolute_path: PathBuf,
    pub kind: ImpactKind,
    pub previous_sha256: Option<String>,
    pub new_sha256: Option<String>,
    pub size: Option<u64>,
    pub will_backup: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannedPackage {
    pub package_id: String,
    pub version: String,
    pub kind: PackageKind,
    /// Exact dependency packages are separate entries when the caller passes core's
    /// resolved installation plan to `install`.
    pub dependencies: Vec<String>,
    pub declared_conflicts: Vec<String>,
    pub download_size: u64,
    pub archive_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentPlan {
    pub packages: Vec<PlannedPackage>,
    pub impacts: Vec<DeploymentImpact>,
    pub compatibility_warnings: Vec<String>,
    pub conflicts: Vec<String>,
    pub total_download_size: u64,
}

impl DeploymentPlan {
    pub fn requires_overwrite_permission(&self) -> bool {
        !self.conflicts.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentReceipt {
    pub transaction_id: String,
    pub impacts: Vec<DeploymentImpact>,
    pub installed_mods: Vec<String>,
    pub runtime_version: Option<String>,
}

#[derive(Debug)]
enum Action {
    Replace {
        source: VerifiedPayload,
        target: String,
        before: Option<Snapshot>,
        history: Option<Box<FileBackup>>,
    },
    Delete {
        target: String,
        before: Snapshot,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RequirementsFile {
    schema_version: u32,
    #[serde(default)]
    mods: BTreeMap<String, ModConstraints>,
}

impl Default for RequirementsFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            mods: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ModConstraints {
    version: String,
    #[serde(default)]
    dependencies: Vec<VersionedRule>,
    #[serde(default)]
    conflicts: Vec<VersionedRule>,
    runtime_version_requirement: Option<String>,
    #[serde(default)]
    plugin_guids: Vec<String>,
}

#[derive(Debug)]
struct BuiltPlan {
    public: DeploymentPlan,
    state_after: InstanceState,
    actions: Vec<Action>,
    requirements_before: Option<Vec<u8>>,
    requirements_after: RequirementsFile,
    new_history: Vec<FileBackup>,
    retired_backups: Vec<PathBuf>,
    prune_roots: Vec<PathBuf>,
    #[cfg(test)]
    fail_after: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct LocalManager {
    store: LocalStore,
}

impl LocalManager {
    pub fn new(store: LocalStore) -> Self {
        Self { store }
    }

    pub fn bootstrap(data_root: impl Into<PathBuf>) -> Result<Self> {
        Ok(Self::new(LocalStore::bootstrap(data_root)?))
    }

    pub fn store(&self) -> &LocalStore {
        &self.store
    }

    pub fn settings(&self) -> Result<Settings> {
        self.store.settings()
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.store.save_settings(settings)
    }

    pub fn metadata_cache(&self) -> Result<Option<MetadataCache>> {
        self.store.metadata_cache()
    }

    pub fn save_verified_metadata(&self, cache: &MetadataCache) -> Result<()> {
        self.store.save_verified_metadata(cache)
    }

    fn requirements_path(&self, key: &InstanceKey) -> PathBuf {
        self.store.instance_dir(key).join("requirements.json")
    }

    fn read_requirements(&self, key: &InstanceKey) -> Result<(RequirementsFile, Option<Vec<u8>>)> {
        let path = self.requirements_path(key);
        let (requirements, before) = if path.exists() {
            let bytes = fs::read(&path).at(&path)?;
            let requirements: RequirementsFile = read_json(&path)?;
            if requirements.schema_version != 1 {
                return Err(LocalError::Transaction(format!(
                    "unsupported requirements schema {}",
                    requirements.schema_version
                )));
            }
            (requirements, Some(bytes))
        } else {
            (RequirementsFile::default(), None)
        };
        // Older versions did not record rules. Do not silently turn an installed
        // mod into "no dependencies/GUID/conflicts"; callers must supply verified
        // manifests or remove the legacy installation through an explicit migration.
        if let Some(state) = self.store.load_instance(key)? {
            if let Some(missing) = state
                .installed_mods
                .keys()
                .find(|id| !requirements.mods.contains_key(*id))
            {
                return Err(LocalError::Dependency(format!(
                    "installed mod {missing} has no structured requirements; refusing to infer empty rules from legacy state"
                )));
            }
        }
        Ok((requirements, before))
    }

    fn record_adopted_requirements(requirements: &mut RequirementsFile, manifest: &ModManifest) {
        requirements.mods.insert(
            manifest.mod_metadata.id.to_string(),
            ModConstraints {
                version: manifest.mod_metadata.version.to_string(),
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
                    .map(|requirement| requirement.bepinex_version.to_string()),
                plugin_guids: manifest.plugin_guids.clone(),
            },
        );
    }
    pub fn instance_key(&self, game_root: &Path) -> InstanceKey {
        self.store.instance_key(game_root)
    }

    pub fn state(&self, game_root: &Path) -> Result<InstanceState> {
        let key = self.instance_key(game_root);
        Ok(self
            .store
            .load_instance(&key)?
            .unwrap_or_else(|| InstanceState::new(game_root.to_path_buf())))
    }

    /// Prepares an already cached package for completely offline installation or
    /// rollback to an old version. No HTTP client or registry request is involved.
    pub fn prepare_mod_cached(
        &self,
        manifest: &ModManifest,
        manifest_sha256: String,
        limits: &PackageLimits,
    ) -> Result<PreparedPackage> {
        let package = PackageManifest::from_mod(manifest, manifest_sha256)?;
        self.prepare_cached(package, limits)
    }

    pub fn prepare_runtime_cached(
        &self,
        manifest: &RuntimeManifest,
        manifest_sha256: String,
        limits: &PackageLimits,
    ) -> Result<PreparedPackage> {
        let package = PackageManifest::from_runtime(manifest, manifest_sha256)?;
        self.prepare_cached(package, limits)
    }

    pub fn prepare_cached(
        &self,
        package: PackageManifest,
        limits: &PackageLimits,
    ) -> Result<PreparedPackage> {
        let archive = self
            .store
            .artifact(&package.artifact.sha256.to_string())?
            .ok_or_else(|| LocalError::ArtifactNotCached(package.artifact.sha256.to_string()))?;
        PreparedPackage::open(
            &archive,
            package,
            limits,
            self.store.paths().transactions.as_path(),
        )
    }

    pub fn download_mod<F: ArtifactFetcher>(
        &self,
        manifest: &ModManifest,
        manifest_sha256: String,
        limits: &PackageLimits,
        fetcher: &F,
        progress_: impl FnMut(DownloadProgress),
    ) -> Result<(PreparedPackage, ArtifactDownload)> {
        let package = PackageManifest::from_mod(manifest, manifest_sha256)?;
        self.download_package(package, limits, fetcher, progress_)
    }

    pub fn download_runtime<F: ArtifactFetcher>(
        &self,
        manifest: &RuntimeManifest,
        manifest_sha256: String,
        limits: &PackageLimits,
        fetcher: &F,
        progress_: impl FnMut(DownloadProgress),
    ) -> Result<(PreparedPackage, ArtifactDownload)> {
        let package = PackageManifest::from_runtime(manifest, manifest_sha256)?;
        self.download_package(package, limits, fetcher, progress_)
    }

    pub fn download_package<F: ArtifactFetcher>(
        &self,
        package: PackageManifest,
        limits: &PackageLimits,
        fetcher: &F,
        progress_: impl FnMut(DownloadProgress),
    ) -> Result<(PreparedPackage, ArtifactDownload)> {
        let settings = self.store.settings()?;
        let download = download_artifact(
            &self.store,
            &crate::artifact::ArtifactRequest::new(package.artifact.clone()),
            settings.api_host.as_deref(),
            fetcher,
            progress_,
        )?;
        let prepared = PreparedPackage::open(
            &download.path,
            package,
            limits,
            self.store.paths().transactions.as_path(),
        )?;
        Ok((prepared, download))
    }

    pub fn download_package_with_http(
        &self,
        package: PackageManifest,
        limits: &PackageLimits,
        progress_: impl FnMut(DownloadProgress),
    ) -> Result<(PreparedPackage, ArtifactDownload)> {
        self.download_package(package, limits, &HttpArtifactFetcher::default(), progress_)
    }

    /// Builds a UI-ready plan for all exact packages returned by core dependency
    /// resolution. Runtime prepared in the same slice is ordered before mod payloads.
    pub fn plan_install(
        &self,
        game_root: &Path,
        packages: &[PreparedPackage],
        options: &DeploymentOptions,
    ) -> Result<DeploymentPlan> {
        let key = self.instance_key(game_root);
        let state = self
            .store
            .load_instance(&key)?
            .unwrap_or_else(|| InstanceState::new(game_root.to_path_buf()));
        Ok(self
            .build_install_plan(game_root, state, packages, options)?
            .public)
    }

    pub fn install(
        &self,
        game_root: &Path,
        packages: &[PreparedPackage],
        options: DeploymentOptions,
    ) -> Result<DeploymentReceipt> {
        manually_validate_game_root(game_root)?;
        let key = self.instance_key(game_root);
        let _lock = GameChangeLock::acquire(&self.store, &key)?;
        let state = self
            .store
            .load_instance(&key)?
            .unwrap_or_else(|| InstanceState::new(game_root.to_path_buf()));
        let built = self.build_install_plan(game_root, state, packages, &options)?;
        let public = built.public.clone();
        if built.public.requires_overwrite_permission() && !options.allow_overwrite {
            return Err(LocalError::Conflict {
                paths: built.public.conflicts.clone(),
            });
        }
        let transaction_id = self.apply(&key, built)?;
        Ok(DeploymentReceipt {
            transaction_id,
            impacts: public.impacts,
            installed_mods: packages
                .iter()
                .filter(|package| package.manifest().kind == PackageKind::Mod)
                .map(|package| package.manifest().package_id.clone())
                .collect(),
            runtime_version: packages
                .iter()
                .find(|package| package.manifest().kind == PackageKind::Runtime)
                .map(|package| package.manifest().version.clone()),
        })
    }

    fn build_install_plan(
        &self,
        game_root: &Path,
        mut state_after: InstanceState,
        packages: &[PreparedPackage],
        options: &DeploymentOptions,
    ) -> Result<BuiltPlan> {
        if packages.is_empty() {
            return Err(LocalError::Transaction("no packages selected".into()));
        }
        let key = self.instance_key(game_root);
        let (mut requirements, requirements_before) = self.read_requirements(&key)?;
        let candidate = manually_validate_game_root(game_root)?;
        let assembly = candidate.assembly_sha256;
        let mut public = DeploymentPlan {
            packages: Vec::new(),
            impacts: Vec::new(),
            compatibility_warnings: Vec::new(),
            conflicts: Vec::new(),
            total_download_size: 0,
        };
        let mut ids = BTreeSet::new();
        if packages
            .iter()
            .filter(|p| p.manifest().kind == PackageKind::Runtime)
            .count()
            > 1
        {
            return Err(LocalError::Transaction(
                "only one runtime can be installed per transaction".into(),
            ));
        }
        for package in packages {
            let manifest = package.manifest();
            if !ids.insert((manifest.kind, manifest.package_id.clone())) {
                return Err(LocalError::AlreadyInstalled(manifest.package_id.clone()));
            }
            if !manifest
                .compatible_assembly_sha256
                .iter()
                .any(|hash| hash.eq_ignore_ascii_case(&assembly))
            {
                public.compatibility_warnings.push(format!(
                    "{} {} declares compatibility with different Assembly-CSharp hashes; installed {}",
                    manifest.package_id, manifest.version, assembly
                ));
            }
            public.total_download_size = public
                .total_download_size
                .saturating_add(manifest.artifact.size);
            let exact_dependencies = manifest
                .dependency_summary
                .iter()
                .map(|declared| {
                    let id = declared.split_whitespace().next().unwrap_or_default();
                    let exact = packages
                        .iter()
                        .find(|candidate| candidate.manifest().package_id == id)
                        .map(|package| package.manifest().version.clone())
                        .or_else(|| {
                            state_after
                                .installed_mods
                                .get(id)
                                .map(|installed| installed.version.clone())
                        });
                    match exact {
                        Some(version) => format!("{id} =={version} ({declared})"),
                        None => declared.clone(),
                    }
                })
                .collect();
            public.packages.push(PlannedPackage {
                package_id: manifest.package_id.clone(),
                version: manifest.version.clone(),
                kind: manifest.kind,
                dependencies: exact_dependencies,
                declared_conflicts: manifest.conflict_summary.clone(),
                download_size: manifest.artifact.size,
                archive_sha256: manifest.artifact.sha256.to_string(),
            });
            for declared in &manifest.conflict_summary {
                if let Some(id) = declared.split_whitespace().next() {
                    if state_after.installed_mods.contains_key(id) {
                        public.compatibility_warnings.push(format!(
                            "{} declares a conflict with currently installed {declared}",
                            manifest.package_id
                        ));
                    }
                }
            }
        }

        let mut actions = Vec::new();
        let mut new_history = Vec::new();
        let mut prune_roots = Vec::new();
        // Remove old versions from the logical state first. Existing file bytes remain
        // available to the conflict planner and to transactional overwrite backups.
        let old_mods = packages
            .iter()
            .filter(|p| p.manifest().kind == PackageKind::Mod)
            .filter_map(|p| {
                state_after
                    .installed_mods
                    .get(&p.manifest().package_id)
                    .cloned()
            })
            .collect::<Vec<_>>();
        let old_runtime = if packages
            .iter()
            .any(|p| p.manifest().kind == PackageKind::Runtime)
        {
            state_after.runtime.clone()
        } else {
            None
        };
        for package in packages {
            match package.manifest().kind {
                PackageKind::Mod => {
                    state_after
                        .installed_mods
                        .remove(&package.manifest().package_id);
                    requirements.mods.remove(&package.manifest().package_id);
                }
                PackageKind::Runtime => state_after.runtime = None,
            }
        }
        let mut retired_backups = Vec::new();

        // Installing replaces upgraded files directly; removal is needed only for files
        // which disappeared in the new version and were never shared by another record.
        for old in &old_mods {
            for (relative, expected) in &old.expected_files {
                if packages.iter().any(|package| {
                    package
                        .manifest()
                        .files
                        .iter()
                        .any(|file| file.install_path == *relative)
                }) {
                    continue;
                }
                self.plan_ledger_removal(
                    game_root,
                    &mut state_after,
                    &old.mod_id,
                    relative,
                    expected,
                    &mut actions,
                    &mut public.impacts,
                    &mut prune_roots,
                    &mut retired_backups,
                )?;
            }
        }
        if let Some(old) = &old_runtime {
            let replacement = packages
                .iter()
                .find(|p| p.manifest().kind == PackageKind::Runtime);
            for (relative, expected) in &old.expected_files {
                if replacement.is_some_and(|package| {
                    package
                        .manifest()
                        .files
                        .iter()
                        .any(|file| file.install_path == *relative)
                }) {
                    continue;
                }
                self.plan_runtime_removal(
                    game_root,
                    &mut state_after,
                    &old.runtime_id,
                    relative,
                    expected,
                    &mut actions,
                    &mut public.impacts,
                    &mut prune_roots,
                    &mut retired_backups,
                )?;
            }
        }

        // Runtime comes first regardless of caller order so mods can require it in the
        // resulting state. Mods themselves retain core-resolved exact order.
        let mut ordered = packages.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|package| match package.manifest().kind {
            PackageKind::Runtime => 0,
            PackageKind::Mod => 1,
        });
        let mut incoming_paths = BTreeSet::new();
        let mut planned_targets: BTreeMap<String, (String, u64, String)> = BTreeMap::new();
        for package in ordered {
            let manifest = package.manifest();
            let mut expected_files = BTreeMap::new();
            for file in &manifest.files {
                let target = safe_target(game_root, &file.install_path, manifest.kind)?;
                let key = collision_key(&file.install_path);
                if !incoming_paths.insert((manifest.package_id.clone(), key.clone())) {
                    return Err(LocalError::UnsafePath {
                        path: PathBuf::from(&file.install_path),
                        reason: "duplicate/case-colliding package target".into(),
                    });
                }
                let payload = package.payload(&file.install_path)?;
                debug_assert_eq!(payload.snapshot().sha256, file.sha256);
                debug_assert_eq!(payload.snapshot().size, file.size);
                expected_files.insert(file.install_path.clone(), file.clone());
                let disk_actual = actual_hash_if_file(&target.absolute)?;
                let disk_size = fs::metadata(&target.absolute)
                    .ok()
                    .map(|metadata| metadata.len());
                let planned = planned_targets.get(&key);
                let (actual, current_size) = if let Some((hash, size, _)) = planned {
                    (Some(hash.clone()), Some(*size))
                } else {
                    (disk_actual, disk_size)
                };
                let before = if planned.is_some() {
                    // A target planned earlier in this same operation may not
                    // exist on disk yet. Its prospective size is already part
                    // of the plan; physical identity is checked before apply.
                    actual.as_ref().map(|sha256| Snapshot {
                        sha256: sha256.clone(),
                        size: current_size.expect("planned targets always record a size"),
                    })
                } else {
                    snapshot_for_optional_hash(&actual, &target.absolute)?
                };
                let upper_other_layer = state_after.overwrite_history.iter().any(|entry| {
                    entry.relative_path == file.install_path
                        && entry.owner_mod_id != manifest.package_id
                });
                let replacing_same_package = match manifest.kind {
                    PackageKind::Mod => {
                        !upper_other_layer
                            && old_mods
                                .iter()
                                .find(|old| old.mod_id == manifest.package_id)
                                .is_some_and(|old| {
                                    old.expected_files.contains_key(&file.install_path)
                                })
                    }
                    PackageKind::Runtime => old_runtime
                        .as_ref()
                        .is_some_and(|old| old.expected_files.contains_key(&file.install_path)),
                };
                match actual {
                    None => {
                        actions.push(Action::Replace {
                            source: payload,
                            target: file.install_path.clone(),
                            before,
                            history: None,
                        });
                        public.impacts.push(impact(
                            &manifest.package_id,
                            &file.install_path,
                            &target.absolute,
                            ImpactKind::Install,
                            None,
                            Some(file.sha256.clone()),
                            Some(file.size),
                        ));
                    }
                    Some(actual) if actual == file.sha256 && current_size == Some(file.size) => {
                        let shared = mods_expect(&state_after, &file.install_path, &actual)
                            || state_after.runtime.as_ref().is_some_and(|runtime| {
                                runtime
                                    .expected_files
                                    .get(&file.install_path)
                                    .is_some_and(|expected| expected.sha256 == actual)
                            });
                        public.impacts.push(impact(
                            &manifest.package_id,
                            &file.install_path,
                            &target.absolute,
                            if shared {
                                ImpactKind::Shared
                            } else {
                                ImpactKind::Unchanged
                            },
                            Some(actual),
                            Some(file.sha256.clone()),
                            Some(file.size),
                        ));
                    }
                    Some(actual) => {
                        if !replacing_same_package {
                            public.conflicts.push(file.install_path.clone());
                        }
                        let previous_owner =
                            actual_owner(&state_after, &file.install_path, &actual)
                                .unwrap_or_default();
                        let history = if replacing_same_package {
                            None
                        } else {
                            let id = unique_suffix();
                            Some(FileBackup {
                                backup_file: Some(format!("backups/{id}.bin")),
                                id,
                                relative_path: file.install_path.clone(),
                                owner_mod_id: manifest.package_id.clone(),
                                previous_mod_id: if previous_owner.is_empty() {
                                    None
                                } else {
                                    Some(previous_owner)
                                },
                                existed: true,
                                sha256: Some(actual.clone()),
                                size: current_size,
                            })
                        };
                        if let Some(history) = &history {
                            new_history.push(history.clone());
                        }
                        actions.push(Action::Replace {
                            source: payload,
                            target: file.install_path.clone(),
                            before,
                            history: history.map(Box::new),
                        });
                        public.impacts.push(DeploymentImpact {
                            package_id: manifest.package_id.clone(),
                            relative_path: file.install_path.clone(),
                            absolute_path: target.absolute.clone(),
                            kind: ImpactKind::Overwrite,
                            previous_sha256: Some(actual),
                            new_sha256: Some(file.sha256.clone()),
                            size: Some(file.size),
                            will_backup: true,
                        });
                    }
                }
                planned_targets.insert(
                    key,
                    (file.sha256.clone(), file.size, manifest.package_id.clone()),
                );
            }
            match manifest.kind {
                PackageKind::Mod => {
                    requirements.mods.insert(
                        manifest.package_id.clone(),
                        ModConstraints {
                            version: manifest.version.clone(),
                            dependencies: manifest.dependencies.clone(),
                            conflicts: manifest.conflicts.clone(),
                            runtime_version_requirement: manifest
                                .runtime_version_requirement
                                .clone(),
                            plugin_guids: manifest.plugin_guids.clone(),
                        },
                    );
                    state_after.installed_mods.insert(
                        manifest.package_id.clone(),
                        InstalledMod {
                            mod_id: manifest.package_id.clone(),
                            version: manifest.version.clone(),
                            manifest_sha256: manifest.manifest_sha256.clone(),
                            archive_sha256: manifest.artifact.sha256.to_string(),
                            expected_files,
                            installed_at: time::OffsetDateTime::now_utc(),
                            exclusive_directories: normalized_exclusives(manifest)?,
                        },
                    );
                }
                PackageKind::Runtime => {
                    state_after.runtime = Some(InstalledRuntime {
                        runtime_id: manifest.package_id.clone(),
                        version: manifest.version.clone(),
                        manifest_sha256: manifest.manifest_sha256.clone(),
                        archive_sha256: manifest.artifact.sha256.to_string(),
                        expected_files,
                        installed_at: time::OffsetDateTime::now_utc(),
                    });
                }
            }
        }
        state_after.overwrite_history.extend(new_history.clone());
        public.conflicts.sort();
        public.conflicts.dedup();
        if public.requires_overwrite_permission() && !options.allow_overwrite {
            // Return the plan to the UI rather than throwing here. `install` enforces
            // this conflict gate immediately before the first mutation.
        }
        let compatibility_warnings =
            validate_final_requirements(&state_after, &requirements, false)?;
        let requirements_after = requirements;
        Ok(BuiltPlan {
            requirements_before,
            requirements_after,
            public: DeploymentPlan {
                compatibility_warnings,
                ..public
            },
            state_after,
            actions,
            new_history,
            retired_backups,
            prune_roots,
            #[cfg(test)]
            fail_after: None,
        })
    }

    pub fn plan_uninstall(&self, game_root: &Path, mod_id: &str) -> Result<DeploymentPlan> {
        let state = self.state(game_root)?;
        Ok(self.build_uninstall_plan(game_root, state, mod_id)?.public)
    }

    pub fn uninstall(&self, game_root: &Path, mod_id: &str) -> Result<DeploymentReceipt> {
        let key = self.instance_key(game_root);
        let _lock = GameChangeLock::acquire(&self.store, &key)?;
        let state = self.state(game_root)?;
        let built = self.build_uninstall_plan(game_root, state, mod_id)?;
        let public = built.public.clone();
        let transaction_id = self.apply(&key, built)?;
        Ok(DeploymentReceipt {
            transaction_id,
            impacts: public.impacts,
            installed_mods: Vec::new(),
            runtime_version: None,
        })
    }

    fn build_uninstall_plan(
        &self,
        game_root: &Path,
        mut state_after: InstanceState,
        mod_id: &str,
    ) -> Result<BuiltPlan> {
        let installed = state_after
            .installed_mods
            .remove(mod_id)
            .ok_or_else(|| LocalError::ModNotInstalled(mod_id.into()))?;
        let (mut requirements, requirements_before) =
            self.read_requirements(&self.instance_key(game_root))?;
        requirements.mods.remove(mod_id);
        let mut actions = Vec::new();
        let mut impacts = Vec::new();
        let mut prune_roots = Vec::new();
        let mut retired_backups = Vec::new();
        for (relative, expected) in &installed.expected_files {
            self.plan_ledger_removal(
                game_root,
                &mut state_after,
                mod_id,
                relative,
                expected,
                &mut actions,
                &mut impacts,
                &mut prune_roots,
                &mut retired_backups,
            )?;
        }
        let mut protected = protected_paths(&state_after);
        // These files already have removal/restore actions above; do not schedule a
        // second delete while walking the exclusive boundary for unknown extras.
        protected.extend(
            installed
                .expected_files
                .keys()
                .map(|path| collision_key(path)),
        );
        for exclusive in &installed.exclusive_directories {
            let directory = exclusive.trim_end_matches('/');
            let root = safe_target(
                game_root,
                &format!("{directory}/.annw-probe"),
                PackageKind::Mod,
            )?
            .absolute
            .parent()
            .expect("probe has parent")
            .to_path_buf();
            if !root.exists() {
                continue;
            }
            self.plan_exclusive_unknowns(
                game_root,
                mod_id,
                &root,
                &protected,
                &mut actions,
                &mut impacts,
            )?;
            prune_roots.push(root);
        }
        // Drop any lower layers owned solely by the removed mod, and detach upper
        // layers from it. Actual top-level restoration was handled per path above.
        let (removed, retained) = split_history_for_removed_mod(
            std::mem::take(&mut state_after.overwrite_history),
            mod_id,
        );
        state_after.overwrite_history = retained;
        retired_backups.extend(backup_paths(
            &self.store.instance_dir(&self.instance_key(game_root)),
            &removed,
        ));
        let compatibility_warnings =
            validate_final_requirements(&state_after, &requirements, true)?;
        let requirements_after = requirements;
        Ok(BuiltPlan {
            requirements_before,
            requirements_after,
            public: DeploymentPlan {
                packages: Vec::new(),
                impacts,
                compatibility_warnings,
                conflicts: Vec::new(),
                total_download_size: 0,
            },
            state_after,
            actions,
            new_history: Vec::new(),
            retired_backups,
            prune_roots,
            #[cfg(test)]
            fail_after: None,
        })
    }

    pub fn plan_uninstall_runtime(&self, game_root: &Path) -> Result<DeploymentPlan> {
        let state = self.state(game_root)?;
        Ok(self.build_uninstall_runtime_plan(game_root, state)?.public)
    }

    /// Register only a unique, complete signed runtime file set, without touching game files.
    pub fn adopt_runtime(
        &self,
        game_root: &Path,
        candidates: &[(RuntimeManifest, String)],
    ) -> Result<Option<InstalledRuntime>> {
        manually_validate_game_root(game_root)?;
        let key = self.instance_key(game_root);
        let _lock = GameChangeLock::acquire(&self.store, &key)?;
        let mut state = self.state(game_root)?;
        if state.runtime.is_some() {
            return Ok(state.runtime);
        }
        let root = GameRootDir::open(game_root)?;
        let mut matches = Vec::new();
        for (manifest, hash) in candidates {
            let package = PackageManifest::from_runtime(manifest, hash.clone())?;
            let mut complete = !package.files.is_empty();
            for file in &package.files {
                let Some(handle) = root.open_optional(&file.install_path)? else {
                    complete = false;
                    break;
                };
                let actual = crate::secure::hash_open_file(&handle)?;
                if actual.sha256 != file.sha256 || actual.size != file.size {
                    complete = false;
                    break;
                }
            }
            if complete {
                matches.push(InstalledRuntime {
                    runtime_id: package.package_id,
                    version: package.version,
                    manifest_sha256: hash.clone(),
                    archive_sha256: manifest.artifact.sha256.to_string(),
                    expected_files: package
                        .files
                        .into_iter()
                        .map(|file| (file.install_path.clone(), file))
                        .collect(),
                    installed_at: time::OffsetDateTime::now_utc(),
                });
            }
        }
        if matches.len() != 1 {
            return Ok(None);
        }
        let runtime = matches.remove(0);
        state.runtime = Some(runtime.clone());
        self.store.save_instance(&key, &state)?;
        Ok(Some(runtime))
    }

    pub fn uninstall_runtime(&self, game_root: &Path) -> Result<DeploymentReceipt> {
        let key = self.instance_key(game_root);
        let _lock = GameChangeLock::acquire(&self.store, &key)?;
        let state = self.state(game_root)?;
        let built = self.build_uninstall_runtime_plan(game_root, state)?;
        let public = built.public.clone();
        let transaction_id = self.apply(&key, built)?;
        Ok(DeploymentReceipt {
            transaction_id,
            impacts: public.impacts,
            installed_mods: Vec::new(),
            runtime_version: None,
        })
    }

    fn build_uninstall_runtime_plan(
        &self,
        game_root: &Path,
        mut state_after: InstanceState,
    ) -> Result<BuiltPlan> {
        let runtime = state_after
            .runtime
            .take()
            .ok_or(LocalError::RuntimeNotInstalled)?;
        let (requirements, requirements_before) =
            self.read_requirements(&self.instance_key(game_root))?;
        let mut actions = Vec::new();
        let mut impacts = Vec::new();
        let mut prune_roots = Vec::new();
        let mut retired_backups = Vec::new();
        for (relative, expected) in &runtime.expected_files {
            self.plan_runtime_removal(
                game_root,
                &mut state_after,
                &runtime.runtime_id,
                relative,
                expected,
                &mut actions,
                &mut impacts,
                &mut prune_roots,
                &mut retired_backups,
            )?;
        }
        let compatibility_warnings =
            validate_final_requirements(&state_after, &requirements, true)?;
        let requirements_after = requirements;
        Ok(BuiltPlan {
            requirements_before,
            requirements_after,
            public: DeploymentPlan {
                packages: Vec::new(),
                impacts,
                compatibility_warnings,
                conflicts: Vec::new(),
                total_download_size: 0,
            },
            state_after,
            actions,
            new_history: Vec::new(),
            retired_backups,
            prune_roots,
            #[cfg(test)]
            fail_after: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_runtime_removal(
        &self,
        game_root: &Path,
        state_after: &mut InstanceState,
        runtime_id: &str,
        relative: &str,
        expected: &ExpectedFile,
        actions: &mut Vec<Action>,
        impacts: &mut Vec<DeploymentImpact>,
        prune_roots: &mut Vec<PathBuf>,
        retired_backups: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let target = safe_target(game_root, relative, PackageKind::Runtime)?;
        let actual = actual_hash_if_file(&target.absolute)?;
        let history = state_after
            .overwrite_history
            .iter()
            .position(|entry| entry.owner_mod_id == runtime_id && entry.relative_path == relative)
            .map(|index| state_after.overwrite_history.remove(index));
        if let Some(history) = &history {
            retired_backups.extend(backup_paths(
                &self.store.instance_dir(&self.instance_key(game_root)),
                std::slice::from_ref(history),
            ));
            if actual.is_some() {
                if history.existed {
                    let relative_backup = history.backup_file.as_ref().ok_or_else(|| {
                        LocalError::Transaction("runtime history has no backup".into())
                    })?;
                    let source = self
                        .store
                        .instance_dir(&self.instance_key(game_root))
                        .join(relative_backup);
                    if !source.is_file() {
                        return Err(LocalError::Transaction(format!(
                            "required runtime backup is missing: {}",
                            source.display()
                        )));
                    }
                    actions.push(Action::Replace {
                        source: historical_payload(
                            &self.store.instance_dir(&self.instance_key(game_root)),
                            history,
                        )?,
                        target: relative.to_owned(),
                        before: snapshot_for_optional_hash(&actual, &target.absolute)?,
                        history: None,
                    });
                    impacts.push(impact(
                        runtime_id,
                        relative,
                        &target.absolute,
                        ImpactKind::Restore,
                        actual,
                        history.sha256.clone(),
                        history.size,
                    ));
                } else {
                    actions.push(Action::Delete {
                        target: relative.to_owned(),
                        before: required_snapshot_hash(&actual, &target.absolute)?,
                    });
                    impacts.push(impact(
                        runtime_id,
                        relative,
                        &target.absolute,
                        ImpactKind::Remove,
                        actual,
                        None,
                        Some(expected.size),
                    ));
                }
            }
        } else if actual.is_some() {
            actions.push(Action::Delete {
                target: relative.to_owned(),
                before: required_snapshot_hash(&actual, &target.absolute)?,
            });
            impacts.push(impact(
                runtime_id,
                relative,
                &target.absolute,
                ImpactKind::Remove,
                actual,
                None,
                Some(expected.size),
            ));
        }
        if let Some(parent) = target.absolute.parent() {
            prune_roots.push(parent.to_path_buf());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_ledger_removal(
        &self,
        game_root: &Path,
        state_after: &mut InstanceState,
        mod_id: &str,
        relative: &str,
        expected: &ExpectedFile,
        actions: &mut Vec<Action>,
        impacts: &mut Vec<DeploymentImpact>,
        prune_roots: &mut Vec<PathBuf>,
        retired_backups: &mut Vec<PathBuf>,
    ) -> Result<()> {
        let target = safe_target(game_root, relative, PackageKind::Mod)?;
        let actual = actual_hash_if_file(&target.absolute)?;
        let history_index = state_after.overwrite_history.iter().position(|history| {
            history.owner_mod_id == mod_id && history.relative_path == relative
        });
        let history = history_index.map(|index| state_after.overwrite_history.remove(index));
        let other_mod_same = actual
            .as_ref()
            .is_some_and(|actual| mods_expect(state_after, relative, actual));
        let other_mod_claims_path = state_after
            .installed_mods
            .values()
            .any(|installed| installed.expected_files.contains_key(relative));
        let upper_layer_exists = state_after
            .overwrite_history
            .iter()
            .any(|entry| entry.relative_path == relative && entry.owner_mod_id != mod_id);
        let distinct_other_bytes = other_mod_same
            && actual
                .as_deref()
                .is_some_and(|actual| actual != expected.sha256.as_str());
        if upper_layer_exists || distinct_other_bytes {
            // Removing a lower layer must not touch current top-level bytes. Reconnect
            // its immediate upper layer to the previous backup so removing B from
            // A -> B -> C cannot later resurrect B when C is uninstalled.
            if let Some(mut removed_history) = history {
                if let Some(upper) = state_after.overwrite_history.iter_mut().find(|entry| {
                    entry.relative_path == relative
                        && entry.owner_mod_id != mod_id
                        && (entry.previous_mod_id.as_deref() == Some(mod_id)
                            || entry.sha256.as_deref() == Some(expected.sha256.as_str()))
                }) {
                    let instance = self.store.instance_dir(&self.instance_key(game_root));
                    retired_backups.extend(backup_paths(&instance, std::slice::from_ref(upper)));
                    upper.previous_mod_id = removed_history.previous_mod_id.take();
                    upper.existed = removed_history.existed;
                    upper.sha256 = removed_history.sha256.take();
                    upper.size = removed_history.size.take();
                    upper.backup_file = removed_history.backup_file.take();
                }
                if removed_history.backup_file.is_some() {
                    retired_backups.extend(backup_paths(
                        &self.store.instance_dir(&self.instance_key(game_root)),
                        std::slice::from_ref(&removed_history),
                    ));
                }
            } else if let Some(upper) = state_after.overwrite_history.iter_mut().find(|entry| {
                entry.relative_path == relative
                    && entry.owner_mod_id != mod_id
                    && entry.sha256.as_deref() == Some(expected.sha256.as_str())
            }) {
                let instance = self.store.instance_dir(&self.instance_key(game_root));
                retired_backups.extend(backup_paths(&instance, std::slice::from_ref(upper)));
                upper.previous_mod_id = None;
                upper.existed = false;
                upper.sha256 = None;
                upper.size = None;
                upper.backup_file = None;
            }
        } else if let Some(history) = &history {
            retired_backups.extend(backup_paths(
                &self.store.instance_dir(&self.instance_key(game_root)),
                std::slice::from_ref(history),
            ));
            if actual.is_some() {
                if history.existed {
                    let backup = history.backup_file.as_ref().ok_or_else(|| {
                        LocalError::Transaction("history is missing its backup file".into())
                    })?;
                    let source = self
                        .store
                        .instance_dir(&self.instance_key(game_root))
                        .join(backup);
                    if !source.is_file() {
                        return Err(LocalError::Transaction(format!(
                            "required overwrite backup is missing: {}",
                            source.display()
                        )));
                    }
                    actions.push(Action::Replace {
                        source: historical_payload(
                            &self.store.instance_dir(&self.instance_key(game_root)),
                            history,
                        )?,
                        target: relative.to_owned(),
                        before: snapshot_for_optional_hash(&actual, &target.absolute)?,
                        history: None,
                    });
                    impacts.push(impact(
                        mod_id,
                        relative,
                        &target.absolute,
                        ImpactKind::Restore,
                        actual,
                        history.sha256.clone(),
                        history.size,
                    ));
                } else {
                    actions.push(Action::Delete {
                        target: relative.to_owned(),
                        before: required_snapshot_hash(&actual, &target.absolute)?,
                    });
                    impacts.push(impact(
                        mod_id,
                        relative,
                        &target.absolute,
                        ImpactKind::Remove,
                        actual,
                        None,
                        Some(expected.size),
                    ));
                }
            }
        } else if actual.is_some() && !other_mod_claims_path {
            // Delete without comparing against expected: user edits must not strand
            // owned/adopted mod files during upgrade or uninstall.
            actions.push(Action::Delete {
                target: relative.to_owned(),
                before: required_snapshot_hash(&actual, &target.absolute)?,
            });
            impacts.push(impact(
                mod_id,
                relative,
                &target.absolute,
                ImpactKind::Remove,
                actual,
                None,
                Some(expected.size),
            ));
        }
        if target.absolute.parent().is_some() {
            prune_roots.push(target.absolute.parent().unwrap().to_path_buf());
        }
        Ok(())
    }

    fn plan_exclusive_unknowns(
        &self,
        game_root: &Path,
        mod_id: &str,
        directory: &Path,
        protected: &BTreeSet<String>,
        actions: &mut Vec<Action>,
        impacts: &mut Vec<DeploymentImpact>,
    ) -> Result<()> {
        let directory_relative = directory
            .strip_prefix(game_root)
            .map_err(|_| LocalError::UnsafePath {
                path: directory.to_path_buf(),
                reason: "exclusive directory escapes game root".into(),
            })?
            .to_string_lossy()
            .replace('\\', "/");
        let normalized = normalize_relative_path(&directory_relative)?;
        let root = GameRootDir::open(game_root)?;
        for (relative, snapshot) in root.list_exclusive_files(&normalized)? {
            if protected.contains(&collision_key(&relative)) {
                continue;
            }
            let absolute = game_root.join(relative.replace('/', std::path::MAIN_SEPARATOR_STR));
            actions.push(Action::Delete {
                target: relative.clone(),
                before: snapshot.clone(),
            });
            impacts.push(impact(
                mod_id,
                &relative,
                &absolute,
                ImpactKind::RemoveUnknownExclusive,
                Some(snapshot.sha256),
                None,
                Some(snapshot.size),
            ));
        }
        Ok(())
    }
    fn apply(&self, key: &InstanceKey, built: BuiltPlan) -> Result<String> {
        let instance = self.store.instance_dir(key);
        // Every newly written history file is removed on failure, whether or not
        // the failing action happened to reach its persistent-copy step.
        let created_permanent = built
            .new_history
            .iter()
            .map(|history| {
                history
                    .backup_file
                    .as_ref()
                    .map(|relative| instance.join(relative))
                    .ok_or_else(|| {
                        LocalError::Transaction("new history has no persistent backup path".into())
                    })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut transaction = match Transaction::begin(&self.store, &built.state_after.game_root) {
            Ok(transaction) => {
                #[cfg(test)]
                let mut transaction = transaction;
                #[cfg(test)]
                if let Some(count) = built.fail_after {
                    transaction.fail_after(count);
                }
                transaction
            }
            Err(error) => return Err(error),
        };
        let id = transaction.id.clone();
        let result = (|| -> Result<()> {
            for action in &built.actions {
                match action {
                    Action::Replace {
                        source,
                        target,
                        before,
                        history,
                    } => {
                        let persistent = match history {
                            Some(history) => {
                                if history.relative_path != *target
                                    || !built
                                        .new_history
                                        .iter()
                                        .any(|entry| entry == history.as_ref())
                                {
                                    return Err(LocalError::Transaction(format!(
                                        "history is not bound to its action at {target}"
                                    )));
                                }
                                let backup = instance.join(
                                    history.backup_file.as_ref().ok_or_else(|| {
                                        LocalError::Transaction("history has no backup path".into())
                                    })?,
                                );
                                let snapshot = Snapshot {
                                    sha256: history.sha256.clone().ok_or_else(|| {
                                        LocalError::Transaction(
                                            "new history must contain before bytes".into(),
                                        )
                                    })?,
                                    size: history.size.ok_or_else(|| {
                                        LocalError::Transaction(
                                            "new history must contain a before size".into(),
                                        )
                                    })?,
                                };
                                Some((backup, snapshot))
                            }
                            None => None,
                        };
                        transaction.replace(
                            source,
                            target,
                            before.as_ref(),
                            persistent
                                .as_ref()
                                .map(|(path, snapshot)| (path.as_path(), snapshot)),
                        )?;
                    }
                    Action::Delete { target, before } => transaction.delete(target, before)?,
                }
            }
            write_json(&self.requirements_path(key), &built.requirements_after)?;
            self.store.save_instance(key, &built.state_after)?;
            Ok(())
        })();
        if let Err(error) = result {
            let rollback = if transaction.directory().exists() {
                transaction.rollback()
            } else {
                Ok(())
            };
            for path in created_permanent {
                let _ = fs::remove_file(path);
            }
            let requirements_path = self.requirements_path(key);
            let requirements_rollback = match &built.requirements_before {
                Some(bytes) => atomic_write(&requirements_path, bytes),
                None => remove_if_exists(&requirements_path),
            };
            match (rollback, requirements_rollback) {
                (Ok(()), Ok(())) => return Err(error),
                (files, requirements) => {
                    let retained_backups = match &files {
                        Err(LocalError::RollbackIncomplete { backups, .. }) => {
                            Some(backups.clone())
                        }
                        _ => None,
                    };
                    let file_message = files
                        .err()
                        .map(|error| error.to_string())
                        .unwrap_or_default();
                    let requirement_message = requirements
                        .err()
                        .map(|error| error.to_string())
                        .unwrap_or_default();
                    if let Some(backups) = retained_backups {
                        return Err(LocalError::RollbackIncomplete {
                            reason: format!("deployment failed: {error}; files: {file_message}; requirements: {requirement_message}"),
                            backups,
                        });
                    }
                    return Err(LocalError::Transaction(format!(
                        "deployment failed: {error}; files: {file_message}; requirements: {requirement_message}"
                    )));
                }
            }
        }
        transaction.commit()?;
        for path in &built.retired_backups {
            let _ = fs::remove_file(path);
        }
        prune_empty_directories(&built.prune_roots);
        Ok(id)
    }
    /// Adopt an exact hand-installed package without editing game files. Both the
    /// selected manifest and its candidates must be immutable verified manifests,
    /// so dependencies/conflicts/GUIDs survive after this process exits.
    pub fn adopt(
        &self,
        game_root: &Path,
        manifest: &ModManifest,
        manifest_sha256: String,
        versions: &[RegisteredVersion],
    ) -> Result<InstalledMod> {
        manually_validate_game_root(game_root)?;
        let key = self.instance_key(game_root);
        let _lock = GameChangeLock::acquire(&self.store, &key)?;
        let mut state = self
            .store
            .load_instance(&key)?
            .unwrap_or_else(|| InstanceState::new(game_root.to_path_buf()));
        let mod_id = manifest.mod_metadata.id.as_str();
        if state.installed_mods.contains_key(mod_id) {
            return Err(LocalError::AlreadyInstalled(mod_id.into()));
        }
        let (mut requirements, requirements_before) = self.read_requirements(&key)?;
        let state_path = self.store.state_path(&key);
        let state_before = if state_path.exists() {
            Some(fs::read(&state_path).at(&state_path)?)
        } else {
            None
        };
        let installed = adopt_manual_installation(game_root, manifest, manifest_sha256, versions)?;
        Self::record_adopted_requirements(&mut requirements, manifest);
        state
            .installed_mods
            .insert(mod_id.into(), installed.clone());
        let _advisory_warnings = validate_final_requirements(&state, &requirements, true)?;
        let result = (|| -> Result<()> {
            write_json(&self.requirements_path(&key), &requirements)?;
            self.store.save_instance(&key, &state)
        })();
        if let Err(error) = result {
            let requirements_path = self.requirements_path(&key);
            let restore_requirements = match &requirements_before {
                Some(bytes) => atomic_write(&requirements_path, bytes),
                None => remove_if_exists(&requirements_path),
            };
            let restore_state = match &state_before {
                Some(bytes) => atomic_write(&state_path, bytes),
                None => remove_if_exists(&state_path),
            };
            if let (Err(first), Err(second)) = (&restore_requirements, &restore_state) {
                return Err(LocalError::Transaction(format!(
                    "adoption failed: {error}; metadata compensation failed: {first}; {second}"
                )));
            }
            if let Some(first) = restore_requirements
                .as_ref()
                .err()
                .or_else(|| restore_state.as_ref().err())
            {
                return Err(LocalError::Transaction(format!(
                    "adoption failed: {error}; metadata compensation failed: {first}"
                )));
            }
            return Err(error);
        }
        Ok(installed)
    }
    pub fn mod_health(&self, game_root: &Path, mod_id: &str) -> Result<ModHealth> {
        let state = self.state(game_root)?;
        let installed = state
            .installed_mods
            .get(mod_id)
            .ok_or_else(|| LocalError::ModNotInstalled(mod_id.into()))?;
        Ok(check_mod_health(
            game_root,
            installed,
            &state.installed_mods,
        ))
    }

    pub fn runtime_health(&self, game_root: &Path) -> Result<RuntimeHealth> {
        let state = self.state(game_root)?;
        let runtime = state
            .runtime
            .as_ref()
            .ok_or(LocalError::RuntimeNotInstalled)?;
        Ok(check_runtime_health(game_root, runtime))
    }

    pub fn mod_instruments_path(&self, game_root: &Path) -> bool {
        self.state(game_root)
            .map(|state| state.runtime.is_some())
            .unwrap_or(false)
    }
}

fn validate_final_requirements(
    state: &InstanceState,
    requirements: &RequirementsFile,
    allow_missing_runtime: bool,
) -> Result<Vec<String>> {
    let mut compatibility_warnings = Vec::new();
    for (id, manifest) in &requirements.mods {
        if !state.installed_mods.contains_key(id) {
            return Err(LocalError::Dependency(format!(
                "constraint ledger disagrees with installed state for {id}"
            )));
        }
        for dependency in &manifest.dependencies {
            dependency.validate()?;
            let Some(target) = requirements.mods.get(&dependency.mod_id) else {
                return Err(LocalError::Dependency(format!(
                    "{id} requires {} {}",
                    dependency.mod_id, dependency.version_range
                )));
            };
            if !dependency.matches(&target.version)? {
                return Err(LocalError::Dependency(format!(
                    "{id} requires {} {}, but {} is selected",
                    dependency.mod_id, dependency.version_range, target.version
                )));
            }
        }
        for conflict in &manifest.conflicts {
            conflict.validate()?;
            if let Some(target) = requirements.mods.get(&conflict.mod_id) {
                if conflict.matches(&target.version)? {
                    return Err(LocalError::Dependency(format!(
                        "{id} {} conflicts with other selected packages",
                        manifest.version
                    )));
                }
            }
        }
        if let Some(requirement) = &manifest.runtime_version_requirement {
            let range = requirement
                .parse::<annw_mod_core::RuntimeVersionRange>()
                .map_err(|error| {
                    LocalError::Transaction(format!(
                        "invalid stored runtime requirement {requirement}: {error}"
                    ))
                })?;
            let Some(runtime) = &state.runtime else {
                // Inspection/adoption and removal must work after runtime removal.
                // Installing a mod still requires selecting its runtime first.
                if !allow_missing_runtime {
                    return Err(LocalError::Dependency(format!(
                        "{id} requires BepInEx {requirement}, but no runtime is selected"
                    )));
                }
                compatibility_warnings.push(format!(
                    "{id} requires BepInEx {requirement}, but no runtime is selected"
                ));
                continue;
            };
            let version = runtime
                .version
                .parse::<annw_mod_core::RuntimeVersion>()
                .map_err(|error| {
                    LocalError::Transaction(format!(
                        "invalid installed runtime version {}: {error}",
                        runtime.version
                    ))
                })?;
            if !range.matches(&version) {
                compatibility_warnings.push(format!(
                    "{id} requires BepInEx {requirement}, but actual runtime version is {}",
                    runtime.version
                ));
            }
        }
    }
    let mut guids = BTreeMap::<String, String>::new();
    for (id, manifest) in &requirements.mods {
        for guid in &manifest.plugin_guids {
            let folded = guid.to_lowercase();
            if let Some(previous) = guids.insert(folded.clone(), id.clone()) {
                if previous != *id {
                    return Err(LocalError::Dependency(format!(
                        "plugin GUID {guid} is shared by {previous} and {id}"
                    )));
                }
            }
        }
        let installed = &state.installed_mods[id];
        for directory in &installed.exclusive_directories {
            let prefix = format!("{}/", directory.trim_end_matches('/'));
            for (other_id, other) in &state.installed_mods {
                if id == other_id {
                    continue;
                }
                if other
                    .expected_files
                    .keys()
                    .any(|path| path.starts_with(&prefix))
                {
                    return Err(LocalError::Dependency(format!(
                        "exclusive directory {directory} owned by {id} contains files from {other_id}"
                    )));
                }
            }
        }
        for file in installed.expected_files.keys() {
            for (other_id, other) in &state.installed_mods {
                if id == other_id {
                    continue;
                }
                if other
                    .expected_files
                    .keys()
                    .any(|path| collision_key(path) == collision_key(file) && path != file)
                {
                    return Err(LocalError::Dependency(format!(
                        "case-insensitive target collision between {id} and {other_id}: {file}"
                    )));
                }
            }
        }
    }
    Ok(compatibility_warnings)
}
fn snapshot_for_optional_hash(actual: &Option<String>, target: &Path) -> Result<Option<Snapshot>> {
    actual
        .as_ref()
        .map(|hash| {
            Ok(Snapshot {
                sha256: hash.clone(),
                size: fs::metadata(target).at(target)?.len(),
            })
        })
        .transpose()
}

fn required_snapshot_hash(actual: &Option<String>, target: &Path) -> Result<Snapshot> {
    snapshot_for_optional_hash(actual, target)?.ok_or_else(|| {
        LocalError::Transaction(format!(
            "required target has vanished during planning: {}",
            target.display()
        ))
    })
}

fn historical_payload(instance: &Path, history: &FileBackup) -> Result<VerifiedPayload> {
    let relative = history
        .backup_file
        .as_ref()
        .ok_or_else(|| LocalError::Transaction("required overwrite backup is missing".into()))?;
    let snapshot = Snapshot {
        sha256: history
            .sha256
            .clone()
            .ok_or_else(|| LocalError::Transaction("overwrite backup hash is missing".into()))?,
        size: history
            .size
            .ok_or_else(|| LocalError::Transaction("overwrite backup size is missing".into()))?,
    };
    VerifiedPayload::from_path(&instance.join(relative), &snapshot)
}
fn actual_hash_if_file(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => hash_file(path).map(Some),
        Ok(metadata) if metadata.file_type().is_symlink() => Err(LocalError::UnsafePath {
            path: path.to_path_buf(),
            reason: "refusing symbolic link target".into(),
        }),
        Ok(_) => Err(LocalError::UnsafePath {
            path: path.to_path_buf(),
            reason: "managed target is not a regular file".into(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(LocalError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn mods_expect(state: &InstanceState, relative: &str, sha256: &str) -> bool {
    state.installed_mods.values().any(|installed| {
        installed
            .expected_files
            .get(relative)
            .is_some_and(|file| file.sha256 == sha256)
    })
}

fn actual_owner(state: &InstanceState, relative: &str, actual: &str) -> Option<String> {
    state
        .installed_mods
        .values()
        .filter(|installed| {
            installed
                .expected_files
                .get(relative)
                .is_some_and(|file| file.sha256 == actual)
        })
        .max_by_key(|installed| installed.installed_at)
        .map(|installed| installed.mod_id.clone())
        .or_else(|| {
            state
                .installed_mods
                .values()
                .find(|installed| installed.expected_files.contains_key(relative))
                .map(|installed| installed.mod_id.clone())
        })
}

fn protected_paths(state: &InstanceState) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    for installed in state.installed_mods.values() {
        result.extend(
            installed
                .expected_files
                .keys()
                .map(|path| collision_key(path)),
        );
    }
    if let Some(runtime) = &state.runtime {
        result.extend(
            runtime
                .expected_files
                .keys()
                .map(|path| collision_key(path)),
        );
    }
    result
}

fn normalized_exclusives(manifest: &PackageManifest) -> Result<Vec<String>> {
    manifest
        .exclusive_directories
        .iter()
        .map(|path| {
            let normalized = normalize_relative_path(path.trim_end_matches('/'))?;
            if matches!(
                normalized.to_ascii_lowercase().as_str(),
                "bepinex/plugins" | "bepinex/patchers" | "bepinex/config"
            ) {
                return Err(LocalError::UnsafePath {
                    path: PathBuf::from(normalized),
                    reason: "shared install roots cannot be exclusive cleanup directories".into(),
                });
            }
            Ok(normalized)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn impact(
    package_id: &str,
    relative: &str,
    absolute: &Path,
    kind: ImpactKind,
    previous_sha256: Option<String>,
    new_sha256: Option<String>,
    size: Option<u64>,
) -> DeploymentImpact {
    DeploymentImpact {
        package_id: package_id.into(),
        relative_path: relative.into(),
        absolute_path: absolute.to_path_buf(),
        kind,
        previous_sha256,
        new_sha256,
        size,
        will_backup: matches!(
            kind,
            ImpactKind::Remove
                | ImpactKind::Overwrite
                | ImpactKind::Restore
                | ImpactKind::RemoveUnknownExclusive
        ),
    }
}

fn backup_paths(instance: &Path, histories: &[FileBackup]) -> Vec<PathBuf> {
    histories
        .iter()
        .filter_map(|history| history.backup_file.as_ref())
        .map(|path| instance.join(path))
        .collect()
}

fn split_history_for_removed_mod(
    history: Vec<FileBackup>,
    mod_id: &str,
) -> (Vec<FileBackup>, Vec<FileBackup>) {
    history
        .into_iter()
        .partition(|entry| entry.owner_mod_id == mod_id)
}

fn prune_empty_directories(roots: &[PathBuf]) {
    let mut roots = roots.to_vec();
    roots.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    roots.dedup();
    for root in roots {
        let mut current = root;
        // Stop at managed grouping roots, never recursively deleting BepInEx or game.
        while current.file_name().is_some_and(|name| {
            !name.eq_ignore_ascii_case("plugins")
                && !name.eq_ignore_ascii_case("patchers")
                && !name.eq_ignore_ascii_case("config")
                && !name.eq_ignore_ascii_case("core")
                && !name.eq_ignore_ascii_case("BepInEx")
        }) {
            match fs::remove_dir(&current) {
                Ok(()) => {}
                Err(_) => break,
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent.to_path_buf();
        }
    }
}
