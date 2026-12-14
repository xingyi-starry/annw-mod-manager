use crate::state::TrustedSnapshot;
use annw_mod_core::{
    ModDependency as CoreDependency, ModId, ModManifest, PackageVersion, PlannedInstall,
    RuntimeVersion,
};
use annw_mod_local::{
    DeploymentPlan, FileHealth, GameCandidate as LocalGameCandidate,
    InstalledMod as LocalInstalledMod, LocalManager, ModHealth,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GameCandidateDto {
    pub id: String,
    pub root: String,
    pub source: GameSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GameSource {
    Steam,
    Manual,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BepInExStatusDto {
    pub installed: bool,
    pub managed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    pub healthy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GameContextDto {
    pub root: String,
    pub version: String,
    pub assembly_sha256: String,
    pub bep_in_ex: BepInExStatusDto,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryStatusDto {
    pub state: RegistryState,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refreshed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RegistryState {
    Idle,
    Loading,
    Ready,
    Error,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModFileDto {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModDependencyDto {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModVersionDto {
    pub version: String,
    pub channel: ReleaseChannel,
    pub size: u64,
    pub sha256: String,
    pub published_at: String,
    pub files: Vec<ModFileDto>,
    pub dependencies: Vec<ModDependencyDto>,
    pub conflicts: Vec<ModDependencyDto>,
    pub game_versions: Vec<String>,
    pub bep_in_ex_versions: Vec<String>,
    pub assembly_sha256s: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    Stable,
    Prerelease,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteModDto {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub description: String,
    pub author: String,
    pub license: String,
    pub homepage: String,
    pub tags: Vec<String>,
    pub versions: Vec<ModVersionDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModDto {
    pub id: String,
    pub name: String,
    pub version: String,
    pub health: Health,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    pub path: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Complete,
    Modified,
    Missing,
    Conflict,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    pub api_host: String,
    pub language: String,
    pub check_app_updates: bool,
    pub cache_bytes: u64,
    pub cache_path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequestDto {
    pub mod_id: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalStateDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game: Option<GameContextDto>,
    pub installed: Vec<InstalledModDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapDataDto {
    pub candidates: Vec<GameCandidateDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game: Option<GameContextDto>,
    pub registry: RegistryStatusDto,
    pub mods: Vec<RemoteModDto>,
    pub runtime_versions: Vec<String>,
    pub installed: Vec<InstalledModDto>,
    pub settings: SettingsDto,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityWarningDto {
    pub level: CompatibilityLevel,
    pub code: CompatibilityCode,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CompatibilityLevel {
    Compatible,
    Warning,
    Incompatible,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CompatibilityCode {
    GameVersion,
    BepinexVersion,
    AssemblyMismatch,
    DependencyConflict,
    RuntimeRequirement,
    RuntimeRemoved,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanConflictDto {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_sha256: Option<String>,
    pub reason: ConflictReason,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ConflictReason {
    DifferentHash,
    ForeignFile,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlannedDownloadDto {
    pub mod_id: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlanDto {
    pub operation_id: String,
    pub mod_id: String,
    pub version: String,
    pub downloads: Vec<PlannedDownloadDto>,
    pub target_paths: Vec<String>,
    pub warnings: Vec<CompatibilityWarningDto>,
    pub conflicts: Vec<PlanConflictDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UninstallPlanDto {
    pub operation_id: String,
    pub mod_id: String,
    pub version: String,
    pub target_paths: Vec<String>,
    pub warnings: Vec<CompatibilityWarningDto>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OperationKind {
    Install,
    Update,
    Uninstall,
    Verify,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum OperationStatus {
    Running,
    Completed,
    Failed,
    RolledBack,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationProgressDto {
    pub operation_id: String,
    pub kind: OperationKind,
    pub status: OperationStatus,
    pub phase: String,
    pub completed: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationResultDto {
    pub operation_id: String,
    pub status: OperationStatus,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RefreshRegistryDto {
    pub mods: Vec<RemoteModDto>,
    pub runtime_versions: Vec<String>,
    pub registry: RegistryStatusDto,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CacheResultDto {
    pub freed_bytes: u64,
}

pub fn game_candidate(
    candidate: &LocalGameCandidate,
    source: GameSource,
    snapshot: Option<&TrustedSnapshot>,
) -> GameCandidateDto {
    GameCandidateDto {
        id: annw_mod_local::InstanceKey::for_game_root(&candidate.game_root).as_str()[..16]
            .to_string(),
        root: candidate.game_root.to_string_lossy().into_owned(),
        source,
        version: display_game_version(&candidate.assembly_sha256, snapshot),
    }
}

pub fn game_context(
    manager: &LocalManager,
    candidate: &LocalGameCandidate,
    snapshot: Option<&TrustedSnapshot>,
) -> GameContextDto {
    let runtime = manager
        .state(&candidate.game_root)
        .ok()
        .and_then(|state| state.runtime);
    let runtime_healthy = runtime.as_ref().is_none_or(|_| {
        manager
            .runtime_health(&candidate.game_root)
            .map(|health| health.is_healthy())
            .unwrap_or(false)
    });
    let managed = runtime.is_some();
    let runtime_version = runtime
        .map(|runtime| runtime.version)
        .or_else(|| candidate.bepinex.version.clone());
    GameContextDto {
        root: candidate.game_root.to_string_lossy().into_owned(),
        version: display_game_version(&candidate.assembly_sha256, snapshot)
            .unwrap_or_else(|| "unknown".into()),
        assembly_sha256: candidate.assembly_sha256.clone(),
        bep_in_ex: BepInExStatusDto {
            installed: candidate.bepinex.installed,
            managed,
            version: runtime_version,
            architecture: candidate
                .bepinex
                .installed
                .then(|| concat!("x", "64").to_string()),
            healthy: candidate.bepinex.complete && runtime_healthy,
            path: candidate
                .bepinex
                .installed
                .then(|| "BepInEx\\core\\BepInEx.dll".to_string()),
        },
    }
}

pub fn display_game_version(
    assembly_sha256: &str,
    snapshot: Option<&TrustedSnapshot>,
) -> Option<String> {
    let snapshot = snapshot?;
    let mut versions = snapshot
        .manifests
        .values()
        .flat_map(|versions| versions.values())
        .filter(|manifest| {
            manifest
                .game
                .assembly_sha256
                .iter()
                .any(|hash| hash.to_string().eq_ignore_ascii_case(assembly_sha256))
        })
        .filter_map(|manifest| manifest.game.display_version.clone())
        .collect::<Vec<_>>();
    versions.sort();
    versions.dedup();
    (versions.len() == 1).then(|| versions.remove(0))
}

pub fn remote_mods(snapshot: &TrustedSnapshot) -> Vec<RemoteModDto> {
    snapshot
        .manifests
        .iter()
        .map(|(id, versions)| {
            let display = versions
                .values()
                .max_by(|left, right| left.version().cmp(right.version()))
                .expect("every indexed mod has versions");
            RemoteModDto {
                id: id.to_string(),
                name: display.mod_metadata.name.clone(),
                summary: summary(&display.mod_metadata.description),
                description: display.mod_metadata.description.clone(),
                author: display.mod_metadata.authors.join(", "),
                license: display.mod_metadata.license.clone(),
                homepage: display.mod_metadata.homepage.clone().unwrap_or_default(),
                // The signed schema currently has no tag or summary fields.
                tags: Vec::new(),
                versions: versions
                    .values()
                    .rev()
                    .map(|manifest| remote_version(snapshot, manifest))
                    .collect(),
            }
        })
        .collect()
}

fn summary(description: &str) -> String {
    let first = description
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(description);
    first.chars().take(180).collect()
}

fn remote_version(snapshot: &TrustedSnapshot, manifest: &ModManifest) -> ModVersionDto {
    let dependency = |dependency: &CoreDependency| ModDependencyDto {
        id: dependency.mod_id.to_string(),
        name: mod_name(snapshot, &dependency.mod_id),
        version: dependency.version.to_string(),
    };
    ModVersionDto {
        version: manifest.version().to_string(),
        channel: if manifest.version().is_stable() {
            ReleaseChannel::Stable
        } else {
            ReleaseChannel::Prerelease
        },
        size: manifest.artifact.size,
        sha256: manifest.artifact.sha256.to_string(),
        published_at: snapshot.index.issued_at.clone(),
        files: manifest
            .files
            .iter()
            .map(|file| ModFileDto {
                path: file.install_path.replace('/', "\\"),
                sha256: file.sha256.to_string(),
                size: file.size,
            })
            .collect(),
        dependencies: manifest.dependencies.iter().map(dependency).collect(),
        conflicts: manifest
            .conflicts
            .iter()
            .map(|conflict| ModDependencyDto {
                id: conflict.mod_id.to_string(),
                name: mod_name(snapshot, &conflict.mod_id),
                version: conflict.version.to_string(),
            })
            .collect(),
        game_versions: manifest.game.display_version.clone().into_iter().collect(),
        // The runtime requirement is a range. The frontend displays each string,
        // so retain the complete range as one entry instead of inventing versions.
        bep_in_ex_versions: manifest
            .runtime
            .as_ref()
            .map(|runtime| runtime.bepinex_version.to_string())
            .into_iter()
            .collect(),
        assembly_sha256s: manifest
            .game
            .assembly_sha256
            .iter()
            .map(ToString::to_string)
            .collect(),
    }
}

fn mod_name(snapshot: &TrustedSnapshot, id: &ModId) -> String {
    snapshot
        .manifests
        .get(id)
        .and_then(|versions| versions.values().next_back())
        .map(|manifest| manifest.mod_metadata.name.clone())
        .unwrap_or_else(|| id.to_string())
}

pub fn installed_mods(
    manager: &LocalManager,
    game_root: &Path,
    snapshot: Option<&TrustedSnapshot>,
) -> Result<Vec<InstalledModDto>, annw_mod_local::LocalError> {
    let state = manager.state(game_root)?;
    let mut result = Vec::with_capacity(state.installed_mods.len());
    for installed in state.installed_mods.values() {
        let health = manager.mod_health(game_root, &installed.mod_id)?;
        let mut dto = installed_mod(snapshot, installed, health);
        // Presentation metadata is retained by the receipt's exact manifest digest.
        // It is never used as an unsigned source for install planning.
        if let Some(manifest) =
            crate::registry::retained_manifest_json(manager.store(), &installed.manifest_sha256)
                .and_then(|json| serde_json::from_str::<ModManifest>(&json).ok())
                .filter(|manifest| {
                    manifest.id().as_str() == installed.mod_id
                        && manifest.version().to_string() == installed.version
                        && manifest.validate().is_ok()
                })
        {
            dto.name = manifest.mod_metadata.name;
        }
        result.push(dto);
    }
    Ok(result)
}

fn installed_mod(
    snapshot: Option<&TrustedSnapshot>,
    installed: &LocalInstalledMod,
    health: ModHealth,
) -> InstalledModDto {
    let name = snapshot
        .and_then(|snapshot| versions_for_id(snapshot, &installed.mod_id))
        .and_then(|versions| versions.values().next_back())
        .map(|manifest| manifest.mod_metadata.name.clone())
        .unwrap_or_else(|| installed.mod_id.clone());
    let latest_version = snapshot.and_then(|snapshot| {
        latest_stable_version(snapshot, &installed.mod_id, &installed.version)
    });
    InstalledModDto {
        id: installed.mod_id.clone(),
        name,
        version: installed.version.clone(),
        health: health_level(&health),
        latest_version,
        path: installed_path(installed),
    }
}

fn versions_for_id<'a>(
    snapshot: &'a TrustedSnapshot,
    id: &str,
) -> Option<&'a BTreeMap<PackageVersion, ModManifest>> {
    snapshot
        .manifests
        .iter()
        .find(|(candidate, _)| candidate.as_str() == id)
        .map(|(_, versions)| versions)
}

fn latest_stable_version(
    snapshot: &TrustedSnapshot,
    mod_id: &str,
    installed_version: &str,
) -> Option<String> {
    let current = installed_version.parse::<PackageVersion>().ok()?;
    versions_for_id(snapshot, mod_id)?
        .keys()
        .rfind(|version| version.is_stable() && *version > &current)
        .map(ToString::to_string)
}

fn health_level(health: &ModHealth) -> Health {
    if health.files.values().any(|health| {
        matches!(
            health,
            FileHealth::Conflicting { .. } | FileHealth::Unsafe { .. }
        )
    }) {
        Health::Conflict
    } else if health
        .files
        .values()
        .any(|health| matches!(health, FileHealth::Missing))
    {
        Health::Missing
    } else if health
        .files
        .values()
        .any(|health| matches!(health, FileHealth::Modified { .. }))
    {
        Health::Modified
    } else {
        Health::Complete
    }
}

fn installed_path(installed: &LocalInstalledMod) -> String {
    if let Some(directory) = installed.exclusive_directories.first() {
        return directory.replace('/', "\\");
    }
    let mut parents = installed
        .expected_files
        .keys()
        .filter_map(|path| path.rsplit_once('/').map(|(parent, _)| parent))
        .collect::<Vec<_>>();
    parents.sort();
    parents.dedup();
    if parents.len() == 1 {
        parents.remove(0).replace('/', "\\")
    } else {
        installed
            .expected_files
            .keys()
            .next()
            .cloned()
            .unwrap_or_default()
            .replace('/', "\\")
    }
}

#[derive(Clone, Copy)]
pub struct InstallPlanContext<'a> {
    /// Trusted resolver root, never the display DTO received from a WebView.
    pub selected_id: &'a str,
    pub selected_version: &'a str,
    pub candidate: &'a LocalGameCandidate,
    pub installed: &'a annw_mod_local::InstanceState,
    pub actual_game_version: Option<&'a str>,
}

pub fn install_plan_dto(
    operation_id: String,
    installs: &[PlannedInstall],
    runtime: Option<(&str, &annw_mod_core::RuntimeManifest)>,
    deployment: &DeploymentPlan,
    context: InstallPlanContext<'_>,
) -> InstallPlanDto {
    let InstallPlanContext {
        selected_id,
        selected_version,
        candidate,
        installed,
        actual_game_version,
    } = context;
    let installs = installs
        .iter()
        .filter(|planned| !planned.already_installed)
        .cloned()
        .collect::<Vec<_>>();
    let mut downloads = installs
        .iter()
        .map(|planned| PlannedDownloadDto {
            mod_id: planned.manifest.id().to_string(),
            name: planned.manifest.mod_metadata.name.clone(),
            version: planned.version.to_string(),
            url: planned.artifact.urls.first().cloned().unwrap_or_default(),
            sha256: planned.artifact.sha256.to_string(),
            size: planned.artifact.size,
        })
        .collect::<Vec<_>>();
    if let Some((runtime_id, manifest)) = runtime {
        downloads.insert(
            0,
            PlannedDownloadDto {
                mod_id: runtime_id.to_string(),
                name: manifest.runtime.name.clone(),
                version: manifest.runtime.version.to_string(),
                url: manifest.artifact.urls.first().cloned().unwrap_or_default(),
                sha256: manifest.artifact.sha256.to_string(),
                size: manifest.artifact.size,
            },
        );
    }
    let mut warnings = compatibility_warnings(
        &installs,
        runtime.map(|(_, m)| m),
        candidate,
        installed,
        actual_game_version,
    );
    if !deployment.compatibility_warnings.is_empty() {
        warnings.push(CompatibilityWarningDto {
            level: CompatibilityLevel::Warning,
            code: CompatibilityCode::RuntimeRequirement,
            message: String::new(),
        });
    }
    let conflicts = deployment
        .conflicts
        .iter()
        .filter_map(|relative| {
            let impact = deployment
                .impacts
                .iter()
                .find(|impact| impact.relative_path == *relative)?;
            let managed = installed
                .installed_mods
                .values()
                .any(|installed| installed.expected_files.contains_key(relative));
            Some(PlanConflictDto {
                path: impact.absolute_path.to_string_lossy().into_owned(),
                expected_sha256: impact.new_sha256.clone(),
                actual_sha256: impact.previous_sha256.clone(),
                reason: if managed {
                    ConflictReason::DifferentHash
                } else {
                    ConflictReason::ForeignFile
                },
            })
        })
        .collect();
    InstallPlanDto {
        operation_id,
        mod_id: selected_id.to_string(),
        version: selected_version.to_string(),
        downloads,
        target_paths: deployment_paths(deployment),
        warnings,
        conflicts,
    }
}

pub fn uninstall_plan_dto(
    operation_id: String,
    mod_id: String,
    version: String,
    deployment: &DeploymentPlan,
) -> UninstallPlanDto {
    let mut warnings = Vec::new();
    if mod_id != "bepinex" && !deployment.compatibility_warnings.is_empty() {
        warnings.push(CompatibilityWarningDto {
            level: CompatibilityLevel::Warning,
            code: CompatibilityCode::RuntimeRequirement,
            message: String::new(),
        });
    }
    if mod_id == "bepinex" {
        warnings.push(CompatibilityWarningDto {
            level: CompatibilityLevel::Warning,
            code: CompatibilityCode::RuntimeRemoved,
            message: String::new(),
        });
    }
    UninstallPlanDto {
        operation_id,
        mod_id,
        version,
        target_paths: deployment_paths(deployment),
        warnings,
    }
}

fn deployment_paths(deployment: &DeploymentPlan) -> Vec<String> {
    let mut paths = deployment
        .impacts
        .iter()
        .map(|impact| impact.absolute_path.to_string_lossy().into_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn compatibility_warnings(
    installs: &[PlannedInstall],
    runtime: Option<&annw_mod_core::RuntimeManifest>,
    game: &LocalGameCandidate,
    installed: &annw_mod_local::InstanceState,
    actual_game_version: Option<&str>,
) -> Vec<CompatibilityWarningDto> {
    let mut warnings = Vec::new();
    if let Some(runtime) = runtime.filter(|runtime| {
        !runtime
            .game
            .assembly_sha256
            .iter()
            .any(|hash| hash.to_string().eq_ignore_ascii_case(&game.assembly_sha256))
    }) {
        warnings.push(CompatibilityWarningDto {
            level: CompatibilityLevel::Incompatible,
            code: CompatibilityCode::AssemblyMismatch,
            message: format!(
                "BepInEx {} declares compatibility with a different Assembly-CSharp SHA-256.",
                runtime.runtime.version
            ),
        });
    }
    let runtime_version = runtime
        .map(|manifest| manifest.runtime.version.to_string())
        .or_else(|| game.bepinex.version.clone())
        .and_then(|version| version.parse::<RuntimeVersion>().ok());
    for planned in installs {
        let manifest = &planned.manifest;
        let id = manifest.id();
        if !manifest
            .game
            .assembly_sha256
            .iter()
            .any(|hash| hash.to_string().eq_ignore_ascii_case(&game.assembly_sha256))
        {
            warnings.push(CompatibilityWarningDto {
                level: CompatibilityLevel::Incompatible,
                code: CompatibilityCode::AssemblyMismatch,
                message: format!(
                    "{id} {} was not built for Assembly-CSharp SHA-256 {}.",
                    manifest.version(),
                    game.assembly_sha256
                ),
            });
        }
        if let Some(required) = manifest
            .game
            .display_version
            .as_deref()
            .filter(|required| actual_game_version.is_some_and(|actual| actual != *required))
        {
            warnings.push(CompatibilityWarningDto {
                level: CompatibilityLevel::Warning,
                code: CompatibilityCode::GameVersion,
                message: format!(
                    "{id} declares game version {required}; the installed display version is {}.",
                    actual_game_version.unwrap_or("unknown")
                ),
            });
        }
        if let Some(requirement) = &manifest.runtime {
            let matches = runtime_version
                .as_ref()
                .is_some_and(|version| requirement.bepinex_version.matches(version));
            if !matches {
                warnings.push(CompatibilityWarningDto {
                    level: CompatibilityLevel::Warning,
                    code: CompatibilityCode::BepinexVersion,
                    message: format!(
                        "{id} requires BepInEx {}; installed/selected runtime is {}.",
                        requirement.bepinex_version,
                        runtime_version
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "not available".into())
                    ),
                });
            }
        }
        for conflict in &manifest.conflicts {
            if installed
                .installed_mods
                .get(conflict.mod_id.as_str())
                .and_then(|item| item.version.parse::<PackageVersion>().ok())
                .is_some_and(|version| conflict.version.matches(&version))
            {
                warnings.push(CompatibilityWarningDto {
                    level: CompatibilityLevel::Incompatible,
                    code: CompatibilityCode::DependencyConflict,
                    message: format!(
                        "{id} conflicts with installed {} {} ({}).",
                        conflict.mod_id,
                        installed.installed_mods[conflict.mod_id.as_str()].version,
                        conflict.version
                    ),
                });
            }
        }
    }
    warnings
}

pub fn canonical_equal<T: Serialize, U: Serialize>(trusted: &T, received: &U) -> bool {
    match (
        serde_json::to_value(trusted),
        serde_json::to_value(received),
    ) {
        (Ok(trusted), Ok(received)) => trusted == received,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_comparison_rejects_display_field_tampering() {
        let trusted = InstallPlanDto {
            operation_id: "op-1".into(),
            mod_id: "safe.mod".into(),
            version: "1.0.0".into(),
            downloads: vec![PlannedDownloadDto {
                mod_id: "safe.mod".into(),
                name: "Safe".into(),
                version: "1.0.0".into(),
                url: "https://example.com/original.zip".into(),
                sha256: "a".repeat(64),
                size: 10,
            }],
            target_paths: vec!["C:\\game\\BepInEx\\plugins\\safe.dll".into()],
            warnings: vec![],
            conflicts: vec![],
        };
        let mut received = trusted.clone();
        assert!(canonical_equal(&trusted, &received));
        received.downloads[0].url = "https://attacker.invalid/payload.zip".into();
        assert!(!canonical_equal(&trusted, &received));
        received = trusted.clone();
        received.target_paths[0] = "C:\\other-game\\payload.dll".into();
        assert!(!canonical_equal(&trusted, &received));
    }

    #[test]
    fn serde_contract_uses_camel_case_and_optional_fields() {
        let status = RegistryStatusDto {
            state: RegistryState::Error,
            source: "cache (offline)".into(),
            refreshed_at: None,
            error: Some("offline".into()),
        };
        let value = serde_json::to_value(status).unwrap();
        assert!(value.get("refreshedAt").is_none());
        assert_eq!(value["source"], "cache (offline)");
    }
}
