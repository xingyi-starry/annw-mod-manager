use crate::error::{CommandError, CommandResult};
use crate::model::*;
use crate::registry;
use crate::state::{
    next_operation_id, select_startup_root, AppState, PendingInstall, PendingPlan, PendingUninstall,
};
use crate::update::{self, AppUpdateDto};
use annw_mod_core::{
    resolve_install_plan, InstallationPlan, ModManifest, PackageVersion, ResolverContext,
    RuntimeManifest, RuntimeVersion,
};
use annw_mod_local::{
    manually_validate_game_root, DeploymentOptions, HttpArtifactFetcher, InstanceState, LocalError,
    PackageLimits, PreparedPackage, RegisteredVersion, SteamDiscovery,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};

async fn blocking<T, F>(work: F) -> CommandResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> CommandResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| CommandError::new("background-task-failed", error.to_string()))?
}

#[tauri::command]
pub async fn discover_games(state: State<'_, AppState>) -> CommandResult<Vec<GameCandidateDto>> {
    let state = state.inner().clone();
    blocking(move || discover_games_inner(&state)).await
}

#[tauri::command]
pub async fn select_game_root(
    root: String,
    state: State<'_, AppState>,
    app: AppHandle,
) -> CommandResult<BootstrapDataDto> {
    let state = state.inner().clone();
    blocking(move || bootstrap_inner(&state, &app, Some(PathBuf::from(root)))).await
}

#[tauri::command]
pub async fn bootstrap(
    state: State<'_, AppState>,
    app: AppHandle,
) -> CommandResult<BootstrapDataDto> {
    let state = state.inner().clone();
    blocking(move || bootstrap_inner(&state, &app, None)).await
}

#[tauri::command]
pub async fn refresh_registry(state: State<'_, AppState>) -> CommandResult<RefreshRegistryDto> {
    let state = state.inner().clone();
    blocking(move || {
        let _work = state
            .inner
            .work_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let host = registry::effective_api_host(&state.inner.store.settings()?);
        match registry::refresh(&state) {
            Ok(snapshot) => Ok(RefreshRegistryDto {
                mods: remote_mods(&snapshot),
                registry: registry::online_status(&host, &snapshot),
            }),
            Err(error) => {
                let snapshot = state
                    .snapshot()
                    .or(registry::load_cached_snapshot(&state).ok().flatten());
                if let Some(snapshot) = snapshot {
                    Ok(RefreshRegistryDto {
                        registry: registry::cached_status(&snapshot, &error),
                        mods: remote_mods(&snapshot),
                    })
                } else {
                    Ok(RefreshRegistryDto {
                        mods: Vec::new(),
                        registry: registry::failed_status(&error),
                    })
                }
            }
        }
    })
    .await
}

#[tauri::command]
pub async fn plan_install(
    mod_id: String,
    version: String,
    state: State<'_, AppState>,
) -> CommandResult<InstallPlanDto> {
    let state = state.inner().clone();
    blocking(move || plan_install_inner(&state, &mod_id, &version)).await
}

#[tauri::command]
pub async fn install_mod(
    plan: InstallPlanDto,
    backup_conflicts: bool,
    state: State<'_, AppState>,
    app: AppHandle,
) -> CommandResult<OperationResultDto> {
    let state = state.inner().clone();
    blocking(move || install_mod_inner(&state, &app, plan, backup_conflicts)).await
}

#[tauri::command]
pub async fn plan_uninstall(
    mod_id: String,
    state: State<'_, AppState>,
) -> CommandResult<UninstallPlanDto> {
    let state = state.inner().clone();
    blocking(move || plan_uninstall_inner(&state, &mod_id)).await
}

#[tauri::command]
pub async fn uninstall_mod(
    plan: UninstallPlanDto,
    state: State<'_, AppState>,
    app: AppHandle,
) -> CommandResult<OperationResultDto> {
    let state = state.inner().clone();
    blocking(move || uninstall_mod_inner(&state, &app, plan)).await
}

#[tauri::command]
pub async fn verify_installation(
    state: State<'_, AppState>,
    app: AppHandle,
) -> CommandResult<Vec<InstalledModDto>> {
    let state = state.inner().clone();
    blocking(move || verify_installation_inner(&state, &app)).await
}

#[tauri::command]
pub async fn update_settings(
    settings: SettingsDto,
    state: State<'_, AppState>,
) -> CommandResult<SettingsDto> {
    let state = state.inner().clone();
    blocking(move || update_settings_inner(&state, settings)).await
}

#[tauri::command]
pub async fn check_app_updates(state: State<'_, AppState>) -> CommandResult<AppUpdateDto> {
    let state = state.inner().clone();
    blocking(move || update::check(&state)).await
}

#[tauri::command]
pub async fn clear_cache(state: State<'_, AppState>) -> CommandResult<CacheResultDto> {
    let state = state.inner().clone();
    blocking(move || {
        let _work = state
            .inner
            .work_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clear_download_cache(&state.inner.store.paths().artifacts)
    })
    .await
}

fn discover_games_inner(state: &AppState) -> CommandResult<Vec<GameCandidateDto>> {
    let report = SteamDiscovery::default().discover();
    let snapshot = state.snapshot();
    Ok(report
        .candidates
        .iter()
        .map(|candidate| game_candidate(candidate, GameSource::Steam, snapshot.as_ref()))
        .collect())
}

fn bootstrap_inner(
    state: &AppState,
    _app: &AppHandle,
    requested_root: Option<PathBuf>,
) -> CommandResult<BootstrapDataDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(root) = requested_root {
        let root = fs::canonicalize(root)?;
        manually_validate_game_root(&root)?;
        state.save_selected_root(Some(root))?;
    }

    // Cache is loaded and signature/hash verified before launch refresh. Network
    // failure below retains this snapshot and marks its source explicitly offline.
    let cache_error = match registry::load_cached_snapshot(state) {
        Ok(Some(snapshot)) => {
            state.replace_snapshot(snapshot);
            None
        }
        Ok(None) => None,
        Err(error) => Some(error),
    };
    let host = registry::effective_api_host(&state.inner.store.settings()?);
    let registry_status = match registry::refresh(state) {
        Ok(snapshot) => registry::online_status(&host, &snapshot),
        Err(error) => match state.snapshot() {
            Some(snapshot) => registry::cached_status(&snapshot, &error),
            None => registry::failed_status(cache_error.as_ref().unwrap_or(&error)),
        },
    };
    let snapshot = state.snapshot();
    let report = SteamDiscovery::default().discover();
    let selected_root = select_startup_root(state, &report.candidates)?;
    let manual = match selected_root.as_deref() {
        Some(root) => match manually_validate_game_root(root) {
            Ok(candidate) => Some(candidate),
            Err(LocalError::InvalidGameRoot { .. }) => None,
            Err(error) => return Err(error.into()),
        },
        None => None,
    };
    let mut candidates = report
        .candidates
        .iter()
        .map(|candidate| game_candidate(candidate, GameSource::Steam, snapshot.as_ref()))
        .collect::<Vec<_>>();
    if let Some(manual) = &manual {
        if !report
            .candidates
            .iter()
            .any(|candidate| same_game_root(&candidate.game_root, &manual.game_root))
        {
            candidates.push(game_candidate(
                manual,
                GameSource::Manual,
                snapshot.as_ref(),
            ));
        }
    }
    let game_candidate_local = manual.or_else(|| {
        selected_root.and_then(|root| {
            report
                .candidates
                .into_iter()
                .find(|candidate| candidate.game_root == root)
        })
    });
    let game = game_candidate_local
        .as_ref()
        .map(|candidate| game_context(&state.inner.manager, candidate, snapshot.as_ref()));
    let installed = if let Some(candidate) = &game_candidate_local {
        adopt_matching_manual(state, &candidate.game_root)?;
        installed_mods(
            &state.inner.manager,
            &candidate.game_root,
            snapshot.as_ref(),
        )?
    } else {
        Vec::new()
    };
    Ok(BootstrapDataDto {
        candidates,
        game,
        registry: registry_status,
        mods: snapshot.as_ref().map(remote_mods).unwrap_or_default(),
        installed,
        settings: settings_dto(state)?,
    })
}

fn plan_install_inner(
    state: &AppState,
    mod_id: &str,
    version: &str,
) -> CommandResult<InstallPlanDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = selected_game_root(state)?;
    let candidate = manually_validate_game_root(&root)?;
    let snapshot = state.snapshot().ok_or_else(|| {
        CommandError::new(
            "registry-not-ready",
            "No verified registry snapshot is available; refresh metadata first.",
        )
    })?;
    let version = version.parse::<PackageVersion>()?;
    let local_state = state.inner.manager.state(&root)?;
    let installed = installed_resolver_manifests(&snapshot, &local_state, mod_id)?;
    let installation = resolve_install_plan(
        &ResolverContext::new(&snapshot.index, &snapshot.manifests).with_installed(installed),
        mod_id,
        Some(&version),
    )?;
    let runtime = select_runtime(&installation, &snapshot, &local_state, &candidate)?;
    let operation_id = next_operation_id(if local_state.installed_mods.contains_key(mod_id) {
        "update"
    } else {
        "install"
    });
    let prepared = download_packages(state, &installation, runtime.as_ref())?;
    let deployment =
        state
            .inner
            .manager
            .plan_install(&root, &prepared, &DeploymentOptions::default())?;
    drop(prepared);
    let manifest_hashes = manifest_hashes(&installation, &snapshot)?;
    let runtime_hash = runtime
        .as_ref()
        .map(|selected| selected.manifest_sha256.clone());
    let mut trusted_packages = installation.installs.clone();
    trusted_packages.sort_by(|a, b| a.manifest.id().cmp(b.manifest.id()));
    let actual_game_version = display_game_version(&candidate.assembly_sha256, Some(&snapshot));
    let expected = install_plan_dto(
        operation_id.clone(),
        &trusted_packages,
        runtime
            .as_ref()
            .map(|selected| ("bepinex", &selected.manifest)),
        &deployment,
        InstallPlanContext {
            selected_manifest: installation_root_manifest(&installation)?,
            candidate: &candidate,
            installed: &local_state,
            actual_game_version: actual_game_version.as_deref(),
        },
    );
    let pending = PendingInstall {
        instance_key: state.inner.store.instance_key(&root).as_str().to_string(),
        root,
        assembly_sha256: candidate.assembly_sha256,
        generation: snapshot.index.generation,
        update: local_state.installed_mods.contains_key(mod_id),
        installation,
        runtime: runtime.map(|selected| selected.manifest),
        runtime_manifest_sha256: runtime_hash,
        manifest_hashes,
        deployment,
    };
    state
        .inner
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(operation_id, PendingPlan::Install(Box::new(pending)));
    Ok(expected)
}

fn install_mod_inner(
    state: &AppState,
    app: &AppHandle,
    received: InstallPlanDto,
    backup_conflicts: bool,
) -> CommandResult<OperationResultDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pending = state
        .inner
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&received.operation_id)
        .cloned();
    let Some(PendingPlan::Install(pending)) = pending else {
        return Err(CommandError::new(
            "plan-not-found",
            "Install plan is missing, already executed, expired, or belongs to another game/registry refresh.",
        ));
    };
    let kind = if pending.update {
        OperationKind::Update
    } else {
        OperationKind::Install
    };
    let root = selected_game_root(state)?;
    let candidate = manually_validate_game_root(&root)?;
    validate_pending_identity(
        state,
        &pending.root,
        &pending.instance_key,
        &pending.assembly_sha256,
        pending.generation,
        &candidate,
    )?;
    let local_state = state.inner.manager.state(&root)?;
    let current_snapshot = state.snapshot();
    let current_game_version = current_snapshot
        .as_ref()
        .and_then(|snapshot| display_game_version(&candidate.assembly_sha256, Some(snapshot)));
    let selected_manifest = installation_root_manifest(&pending.installation)?;
    let expected = install_plan_dto(
        received.operation_id.clone(),
        &pending.installation.installs,
        pending
            .runtime
            .as_ref()
            .map(|manifest| ("bepinex", manifest)),
        &pending.deployment,
        InstallPlanContext {
            selected_manifest,
            candidate: &candidate,
            installed: &local_state,
            actual_game_version: current_game_version.as_deref(),
        },
    );
    // The received object is evidence of what the user reviewed only. Execution
    // below never reads its mod id, URLs, hashes, targets, conflicts or versions.
    if !canonical_equal(&expected, &received) {
        return Err(CommandError::new(
            "plan-mismatch",
            "Install plan does not exactly match the trusted pending plan; create a new plan.",
        ));
    }
    if !pending.deployment.conflicts.is_empty() && !backup_conflicts {
        emit_simple(
            app,
            &received.operation_id,
            kind,
            OperationStatus::Failed,
            "conflicts",
            "No files were changed; conflicting files require backup acknowledgement.",
            Some("conflict-not-acknowledged"),
        );
        return Err(CommandError::new(
            "conflict-not-acknowledged",
            "No files were changed; conflicting files require backup acknowledgement.",
        ));
    }

    emit_simple(
        app,
        &received.operation_id,
        kind,
        OperationStatus::Running,
        "verify",
        "Reopening content-addressed packages and verifying archive/payload hashes.",
        None,
    );
    let prepared = prepare_pending_install(state, pending.as_ref())?;
    let current =
        state
            .inner
            .manager
            .plan_install(&root, &prepared, &DeploymentOptions::default())?;
    if !canonical_equal(&pending.deployment, &current) {
        return Err(CommandError::new(
            "stale-plan",
            "Files, ledger or runtime changed since planning; no installation was started.",
        ));
    }
    emit_simple(
        app,
        &received.operation_id,
        kind,
        OperationStatus::Running,
        "deploy",
        "Applying the reviewed plan in the local transactional lock.",
        None,
    );
    // The same verified staging set used to rebuild the comparison remains alive
    // through commit, avoiding another extraction and a wider change window.
    match state.inner.manager.install(
        &root,
        &prepared,
        DeploymentOptions {
            allow_overwrite: backup_conflicts,
        },
    ) {
        Ok(receipt) => {
            state
                .inner
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&received.operation_id);
            let message = format!(
                "Installed {} exact package(s) in transaction {}.",
                receipt.installed_mods.len(),
                receipt.transaction_id
            );
            emit_simple(
                app,
                &received.operation_id,
                kind,
                OperationStatus::Completed,
                "finished",
                &message,
                None,
            );
            Ok(OperationResultDto {
                operation_id: received.operation_id,
                status: OperationStatus::Completed,
                message,
                error_code: None,
            })
        }
        Err(error) => {
            let status = deployment_error_status(&error);
            let mapped = CommandError::from(error);
            emit_simple(
                app,
                &received.operation_id,
                kind,
                status,
                if status == OperationStatus::RolledBack {
                    "rolled-back"
                } else {
                    "failed"
                },
                &mapped.message,
                Some(&mapped.code),
            );
            Err(mapped)
        }
    }
}

fn plan_uninstall_inner(state: &AppState, mod_id: &str) -> CommandResult<UninstallPlanDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let root = selected_game_root(state)?;
    let candidate = manually_validate_game_root(&root)?;
    let local_state = state.inner.manager.state(&root)?;
    let installed = local_state.installed_mods.get(mod_id).ok_or_else(|| {
        CommandError::new("not-installed", format!("Mod {mod_id} is not installed."))
    })?;
    let version = installed.version.clone();
    let deployment = state.inner.manager.plan_uninstall(&root, mod_id)?;
    let operation_id = next_operation_id("uninstall");
    let dto = uninstall_plan_dto(
        operation_id.clone(),
        mod_id.to_string(),
        version.clone(),
        &deployment,
    );
    let generation = state
        .snapshot()
        .map(|snapshot| snapshot.index.generation)
        .unwrap_or(0);
    state
        .inner
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            operation_id,
            PendingPlan::Uninstall(Box::new(PendingUninstall {
                instance_key: state.inner.store.instance_key(&root).as_str().to_string(),
                root,
                assembly_sha256: candidate.assembly_sha256,
                generation,
                mod_id: mod_id.to_string(),
                version,
                deployment,
            })),
        );
    Ok(dto)
}

fn uninstall_mod_inner(
    state: &AppState,
    app: &AppHandle,
    received: UninstallPlanDto,
) -> CommandResult<OperationResultDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let pending = state
        .inner
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&received.operation_id)
        .cloned();
    let Some(PendingPlan::Uninstall(pending)) = pending else {
        return Err(CommandError::new(
            "plan-not-found",
            "Uninstall plan is missing, already executed, expired, or belongs to another game/registry refresh.",
        ));
    };
    let root = selected_game_root(state)?;
    let candidate = manually_validate_game_root(&root)?;
    validate_pending_identity(
        state,
        &pending.root,
        &pending.instance_key,
        &pending.assembly_sha256,
        pending.generation,
        &candidate,
    )?;
    let expected = uninstall_plan_dto(
        received.operation_id.clone(),
        pending.mod_id.clone(),
        pending.version.clone(),
        &pending.deployment,
    );
    if !canonical_equal(&expected, &received) {
        return Err(CommandError::new(
            "plan-mismatch",
            "Uninstall plan does not exactly match the trusted pending plan; create a new plan.",
        ));
    }
    let current = state.inner.manager.plan_uninstall(&root, &pending.mod_id)?;
    if !canonical_equal(&pending.deployment, &current) {
        return Err(CommandError::new(
            "stale-plan",
            "Installed files or ledger changed since planning; no uninstall was started.",
        ));
    }
    emit_simple(
        app,
        &received.operation_id,
        OperationKind::Uninstall,
        OperationStatus::Running,
        "backup",
        "Backing up receipt-owned files and applying the reviewed uninstall transaction.",
        None,
    );
    match state.inner.manager.uninstall(&root, &pending.mod_id) {
        Ok(receipt) => {
            state
                .inner
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&received.operation_id);
            let message = format!(
                "Uninstalled {} in transaction {}.",
                pending.mod_id, receipt.transaction_id
            );
            emit_simple(
                app,
                &received.operation_id,
                OperationKind::Uninstall,
                OperationStatus::Completed,
                "finished",
                &message,
                None,
            );
            Ok(OperationResultDto {
                operation_id: received.operation_id,
                status: OperationStatus::Completed,
                message,
                error_code: None,
            })
        }
        Err(error) => {
            let status = deployment_error_status(&error);
            let mapped = CommandError::from(error);
            emit_simple(
                app,
                &received.operation_id,
                OperationKind::Uninstall,
                status,
                if status == OperationStatus::RolledBack {
                    "rolled-back"
                } else {
                    "failed"
                },
                &mapped.message,
                Some(&mapped.code),
            );
            Err(mapped)
        }
    }
}

fn verify_installation_inner(
    state: &AppState,
    app: &AppHandle,
) -> CommandResult<Vec<InstalledModDto>> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    state.invalidate_pending();
    let root = selected_game_root(state)?;
    manually_validate_game_root(&root)?;
    let operation_id = next_operation_id("verify");
    emit_simple(
        app,
        &operation_id,
        OperationKind::Verify,
        OperationStatus::Running,
        "health",
        "Checking receipt-owned files and strictly matching manual installations.",
        None,
    );
    let snapshot = state.snapshot();
    adopt_matching_manual(state, &root)?;
    let result = installed_mods(&state.inner.manager, &root, snapshot.as_ref())?;
    emit_simple(
        app,
        &operation_id,
        OperationKind::Verify,
        OperationStatus::Completed,
        "finished",
        "Health verification completed.",
        None,
    );
    Ok(result)
}

fn adopt_matching_manual(state: &AppState, root: &Path) -> CommandResult<()> {
    let Some(snapshot) = state.snapshot() else {
        return Ok(());
    };
    let existing = state.inner.manager.state(root)?.installed_mods;
    for (id, versions) in &snapshot.manifests {
        if existing.contains_key(id.as_str()) {
            continue;
        }
        let mut registered = Vec::with_capacity(versions.len());
        for (version, manifest) in versions {
            let reference = snapshot
                .index
                .mods
                .get(id)
                .and_then(|references| references.iter().find(|entry| &entry.version == version))
                .ok_or_else(|| {
                    CommandError::integrity("trusted manifest has no signed index entry")
                })?;
            registered.push(RegisteredVersion {
                manifest: manifest.clone(),
                manifest_sha256: reference.manifest_sha256.to_string(),
            });
        }
        let Some(selected) = registered.first() else {
            continue;
        };
        match state.inner.manager.adopt(
            root,
            &selected.manifest,
            selected.manifest_sha256.clone(),
            &registered,
        ) {
            Ok(_) => {}
            Err(LocalError::AdoptionRejected { .. }) => {
                // Missing/partial/modified manual installs are not adopted. Selecting
                // the newest candidate here is only an input preference: the local
                // engine must find a strict and unique complete file-set match.
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn update_settings_inner(state: &AppState, incoming: SettingsDto) -> CommandResult<SettingsDto> {
    let _work = state
        .inner
        .work_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _refresh = state
        .inner
        .refresh_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !matches!(incoming.language.as_str(), "en" | "zh") {
        return Err(CommandError::new(
            "invalid-settings",
            "Desktop language must be `en` or `zh`.",
        ));
    }
    let host = incoming.api_host.trim().trim_end_matches('/').to_string();
    let previous_host = registry::effective_api_host(&state.inner.store.settings()?);
    let host = if host.is_empty() {
        registry::DEFAULT_API_HOST.to_string()
    } else {
        host
    };
    let saved = state.inner.store.update_settings(|settings| {
        settings.api_host = Some(host.clone());
        settings.language = Some(incoming.language.clone());
        settings.check_app_updates = incoming.check_app_updates;
    })?;
    if registry::effective_api_host(&saved) != previous_host {
        state.invalidate_pending();
        *state
            .inner
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
    settings_dto(state)
}

fn selected_game_root(state: &AppState) -> CommandResult<PathBuf> {
    state.selected_root().ok_or_else(|| {
        CommandError::new(
            "game-root-not-selected",
            "Select a valid Tactical Annihilation game root first.",
        )
    })
}

fn same_game_root(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => {
            #[cfg(windows)]
            {
                left.to_string_lossy()
                    .eq_ignore_ascii_case(&right.to_string_lossy())
            }
            #[cfg(not(windows))]
            {
                left == right
            }
        }
        _ => left == right,
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_pending_identity(
    state: &AppState,
    pending_root: &Path,
    instance_key: &str,
    assembly_sha256: &str,
    generation: u64,
    candidate: &annw_mod_local::GameCandidate,
) -> CommandResult<()> {
    let root = selected_game_root(state)?;
    let current_key = state.inner.store.instance_key(&root);
    let current_generation = state
        .snapshot()
        .map(|snapshot| snapshot.index.generation)
        .unwrap_or(0);
    if current_key.as_str() != instance_key
        || state.inner.store.instance_key(pending_root) != current_key
        || candidate.assembly_sha256 != assembly_sha256
        || current_generation != generation
    {
        return Err(CommandError::new(
            "stale-plan",
            "Plan belongs to a different game instance, game assembly, or registry generation.",
        ));
    }
    Ok(())
}

struct SelectedRuntime {
    manifest: RuntimeManifest,
    manifest_sha256: String,
}

fn installation_root_manifest(installation: &InstallationPlan) -> CommandResult<&ModManifest> {
    installation
        .installs
        .iter()
        .find(|planned| planned.manifest.id() == &installation.root)
        .map(|planned| &planned.manifest)
        .ok_or_else(|| {
            CommandError::integrity("resolved installation is missing its trusted root manifest")
        })
}

fn select_runtime(
    installation: &InstallationPlan,
    snapshot: &crate::state::TrustedSnapshot,
    local_state: &InstanceState,
    candidate: &annw_mod_local::GameCandidate,
) -> CommandResult<Option<SelectedRuntime>> {
    let requirements = installation
        .installs
        .iter()
        .filter_map(|install| install.manifest.runtime.as_ref())
        .map(|runtime| &runtime.bepinex_version)
        .collect::<Vec<_>>();
    if requirements.is_empty() {
        return Ok(None);
    }
    let installed_version = local_state
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.version.parse::<RuntimeVersion>().ok());
    if installed_version
        .as_ref()
        .is_some_and(|version| requirements.iter().all(|range| range.matches(version)))
    {
        return Ok(None);
    }
    let references = snapshot.runtimes.get("bepinex").ok_or_else(|| {
        CommandError::new(
            "dependency-resolution-failed",
            "Selected mods require BepInEx but the signed registry has no runtime manifests.",
        )
    })?;
    let mut candidates = references
        .iter()
        .filter(|(_, manifest)| {
            requirements
                .iter()
                .all(|range| range.matches(&manifest.runtime.version))
        })
        .collect::<Vec<_>>();
    // Prefer the exact game assembly, then the newest official runtime. Assembly
    // incompatibility remains a warning rather than an installation block.
    candidates.sort_by(|(_, manifest_a), (_, manifest_b)| {
        let compatible_a = manifest_a.game.assembly_sha256.iter().any(|hash| {
            hash.to_string()
                .eq_ignore_ascii_case(&candidate.assembly_sha256)
        });
        let compatible_b = manifest_b.game.assembly_sha256.iter().any(|hash| {
            hash.to_string()
                .eq_ignore_ascii_case(&candidate.assembly_sha256)
        });
        compatible_b
            .cmp(&compatible_a)
            .then_with(|| manifest_b.runtime.version.cmp(&manifest_a.runtime.version))
    });
    let (_, manifest) = candidates.first().ok_or_else(|| {
        let requirements = requirements
            .iter()
            .map(|range| range.to_string())
            .collect::<Vec<_>>()
            .join(" and ");
        CommandError::new(
            "dependency-resolution-failed",
            format!("No signed BepInEx runtime satisfies {requirements}."),
        )
    })?;
    let reference = snapshot
        .index
        .runtimes
        .get("bepinex")
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.version == manifest.runtime.version)
        })
        .ok_or_else(|| CommandError::integrity("runtime manifest has no signed index reference"))?;
    Ok(Some(SelectedRuntime {
        manifest: (**manifest).clone(),
        manifest_sha256: reference.manifest_sha256.to_string(),
    }))
}

fn installed_resolver_manifests(
    snapshot: &crate::state::TrustedSnapshot,
    local_state: &InstanceState,
    upgrade_target: &str,
) -> CommandResult<Vec<ModManifest>> {
    let mut installed_manifests = Vec::new();
    for installed in local_state.installed_mods.values() {
        // The requested root is replaceable even when its exact requested version
        // equals the ledger version. Every other installed package remains fixed,
        // contributing dependency ranges and conflicts in both directions.
        if installed.mod_id == upgrade_target {
            continue;
        }
        let id = installed.mod_id.parse::<annw_mod_core::ModId>()?;
        let version = installed.version.parse::<PackageVersion>()?;
        let manifest = snapshot
            .manifests
            .get(&id)
            .and_then(|versions| versions.get(&version))
            .cloned()
            .ok_or_else(|| {
                CommandError::new(
                    "installed-metadata-missing",
                    format!(
                        "Installed metadata for {id} {version} is absent from the verified snapshot; cannot safely resolve dependencies."
                    ),
                )
            })?;
        let reference = snapshot
            .index
            .mods
            .get(&id)
            .and_then(|references| references.iter().find(|entry| entry.version == version))
            .ok_or_else(|| {
                CommandError::integrity(format!(
                    "Installed manifest {id} {version} has no signed index reference."
                ))
            })?;
        if !reference
            .manifest_sha256
            .to_string()
            .eq_ignore_ascii_case(&installed.manifest_sha256)
        {
            return Err(CommandError::integrity(format!(
                "Installed ledger manifest digest for {id} {version} differs from the verified snapshot."
            )));
        }
        installed_manifests.push(manifest);
    }
    Ok(installed_manifests)
}

fn manifest_hashes(
    installation: &InstallationPlan,
    snapshot: &crate::state::TrustedSnapshot,
) -> CommandResult<BTreeMap<String, String>> {
    installation
        .installs
        .iter()
        .map(|install| {
            let id = install.manifest.id();
            let reference = snapshot
                .index
                .mods
                .get(id)
                .and_then(|entries| {
                    entries
                        .iter()
                        .find(|entry| &entry.version == install.version())
                })
                .ok_or_else(|| CommandError::integrity("resolved mod has no signed index entry"))?;
            Ok((
                format!("{id}@{}", install.version()),
                reference.manifest_sha256.to_string(),
            ))
        })
        .collect()
}

trait InstallVersion {
    fn version(&self) -> &PackageVersion;
}

impl InstallVersion for annw_mod_core::PlannedInstall {
    fn version(&self) -> &PackageVersion {
        &self.version
    }
}

fn download_packages(
    state: &AppState,
    installation: &InstallationPlan,
    runtime: Option<&SelectedRuntime>,
) -> CommandResult<Vec<PreparedPackage>> {
    let fetcher = HttpArtifactFetcher::default();
    let limits = PackageLimits::default();
    let mut result = Vec::new();
    if let Some(runtime) = runtime {
        let (prepared, _) = state.inner.manager.download_runtime(
            &runtime.manifest,
            runtime.manifest_sha256.clone(),
            &limits,
            &fetcher,
            |_| {},
        )?;
        result.push(prepared);
    }
    for install in &installation.installs {
        if install.already_installed {
            continue;
        }
        let hash = snapshot_manifest_hash_for_download(state, install)?;
        let (prepared, _) =
            state
                .inner
                .manager
                .download_mod(&install.manifest, hash, &limits, &fetcher, |_| {})?;
        result.push(prepared);
    }
    Ok(result)
}

fn snapshot_manifest_hash_for_download(
    state: &AppState,
    install: &annw_mod_core::PlannedInstall,
) -> CommandResult<String> {
    let snapshot = state
        .snapshot()
        .ok_or_else(|| CommandError::new("stale-plan", "registry snapshot changed"))?;
    snapshot
        .index
        .mods
        .get(install.manifest.id())
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.version == install.version)
        })
        .map(|entry| entry.manifest_sha256.to_string())
        .ok_or_else(|| CommandError::integrity("resolved package is absent from signed index"))
}

fn prepare_pending_install(
    state: &AppState,
    pending: &PendingInstall,
) -> CommandResult<Vec<PreparedPackage>> {
    let limits = PackageLimits::default();
    let mut result = Vec::new();
    if let Some(runtime) = &pending.runtime {
        result.push(
            state.inner.manager.prepare_runtime_cached(
                runtime,
                pending.runtime_manifest_sha256.clone().ok_or_else(|| {
                    CommandError::integrity("pending runtime has no signed digest")
                })?,
                &limits,
            )?,
        );
    }
    for install in &pending.installation.installs {
        if install.already_installed {
            continue;
        }
        let key = format!("{}@{}", install.manifest.id(), install.version);
        let hash = pending.manifest_hashes.get(&key).ok_or_else(|| {
            CommandError::integrity(format!(
                "pending package {key} has no signed manifest digest"
            ))
        })?;
        result.push(state.inner.manager.prepare_mod_cached(
            &install.manifest,
            hash.clone(),
            &limits,
        )?);
    }
    Ok(result)
}

fn deployment_error_status(error: &LocalError) -> OperationStatus {
    let rollback_incomplete = matches!(error, LocalError::Transaction(message) if message.contains("rollback incomplete"));
    if rollback_incomplete
        || matches!(
            error,
            LocalError::ChangeLocked | LocalError::Conflict { .. }
        )
    {
        OperationStatus::Failed
    } else {
        OperationStatus::RolledBack
    }
}

fn operation_progress(
    operation_id: &str,
    kind: OperationKind,
    status: OperationStatus,
    phase: &str,
    completed: u64,
    total: u64,
) -> OperationProgressDto {
    OperationProgressDto {
        operation_id: operation_id.to_string(),
        kind,
        status,
        phase: phase.to_string(),
        completed,
        total,
        current_file: None,
        message: None,
        error_code: None,
    }
}

fn emit_simple(
    app: &AppHandle,
    operation_id: &str,
    kind: OperationKind,
    status: OperationStatus,
    phase: &str,
    message: &str,
    error_code: Option<&str>,
) {
    let mut payload = operation_progress(operation_id, kind, status, phase, 1, 1);
    payload.message = Some(message.to_string());
    payload.error_code = error_code.map(str::to_string);
    let _ = app.emit("operation-progress", payload);
}

fn settings_dto(state: &AppState) -> CommandResult<SettingsDto> {
    let settings = state.inner.store.settings()?;
    Ok(SettingsDto {
        api_host: registry::effective_api_host(&settings),
        language: settings.language.unwrap_or_else(|| "en".into()),
        check_app_updates: settings.check_app_updates,
        cache_bytes: directory_size(&state.inner.store.paths().artifacts)?,
        cache_path: state
            .inner
            .store
            .paths()
            .root
            .join("cache")
            .to_string_lossy()
            .into_owned(),
    })
}

fn directory_size(root: &Path) -> CommandResult<u64> {
    let mut total = 0_u64;
    if !root.exists() {
        return Ok(0);
    }
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            total = total.saturating_add(directory_size(&path)?);
        } else if metadata.is_file() {
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(total)
}

fn clear_download_cache(root: &Path) -> CommandResult<CacheResultDto> {
    let mut freed = 0_u64;
    if !root.exists() {
        return Ok(CacheResultDto { freed_bytes: 0 });
    }
    clear_download_cache_inner(root, &mut freed)?;
    Ok(CacheResultDto { freed_bytes: freed })
}

fn clear_download_cache_inner(root: &Path, freed: &mut u64) -> CommandResult<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            clear_download_cache_inner(&path, freed)?;
            let _ = fs::remove_dir(&path);
        } else if metadata.is_file() || metadata.file_type().is_symlink() {
            // This subtree contains only content-addressed download artifacts and
            // interrupted .part files. Metadata, ledgers, backups and game roots
            // are deliberately outside it and are never touched here.
            *freed = freed.saturating_add(metadata.len());
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_bootstrap_selects_and_persists_discovered_game() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("steamapps/common/Tactical Annihilation");
        fs::create_dir_all(root.join("AnnW_Data/Managed")).unwrap();
        fs::create_dir_all(root.join("MonoBleedingEdge/EmbedRuntime")).unwrap();
        fs::write(root.join("AnnW.exe"), b"game").unwrap();
        fs::write(
            root.join("AnnW_Data/Managed/Assembly-CSharp.dll"),
            b"assembly",
        )
        .unwrap();
        fs::write(
            root.join("MonoBleedingEdge/EmbedRuntime/mono-2.0-bdwgc.dll"),
            b"mono",
        )
        .unwrap();
        let candidate = manually_validate_game_root(&root).unwrap();
        let state = AppState::initialize_for_test(&temp.path().join("store")).unwrap();
        let expected = fs::canonicalize(&root).unwrap();

        let selected = select_startup_root(&state, &[candidate]).unwrap();
        assert_eq!(selected.as_deref(), Some(expected.as_path()));
        assert_eq!(state.selected_root().as_deref(), Some(expected.as_path()));
        let session =
            crate::state::read_session(state.inner.store.paths().root.join("session.json"))
                .unwrap();
        assert_eq!(
            session.last_selected_root.as_deref(),
            Some(expected.as_path())
        );
        assert_eq!(
            select_startup_root(&state, &[]).unwrap().as_deref(),
            Some(expected.as_path())
        );
    }

    #[test]
    fn cache_clear_removes_only_artifacts_and_parts() {
        let temp = tempfile::tempdir().unwrap();
        let artifacts = temp.path().join("cache/artifacts/sha256");
        let metadata = temp.path().join("cache/metadata");
        let instances = temp.path().join("instances/instance-1");
        let game = temp.path().join("game/BepInEx/plugins");
        fs::create_dir_all(&artifacts).unwrap();
        fs::create_dir_all(&metadata).unwrap();
        fs::create_dir_all(&instances).unwrap();
        fs::create_dir_all(&game).unwrap();
        fs::write(artifacts.join("a".repeat(64)), b"verified archive").unwrap();
        fs::write(artifacts.join("interrupted.part"), b"partial").unwrap();
        fs::write(metadata.join("current.json"), b"signed cache").unwrap();
        fs::write(instances.join("state.json"), b"ledger").unwrap();
        fs::write(game.join("mod.dll"), b"game payload").unwrap();

        let result = clear_download_cache(&artifacts).unwrap();
        assert_eq!(result.freed_bytes, 23);
        assert_eq!(directory_size(&artifacts).unwrap(), 0);
        assert_eq!(
            fs::read(metadata.join("current.json")).unwrap(),
            b"signed cache"
        );
        assert_eq!(fs::read(instances.join("state.json")).unwrap(), b"ledger");
        assert_eq!(fs::read(game.join("mod.dll")).unwrap(), b"game payload");
    }
}
