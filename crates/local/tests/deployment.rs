mod common;

use annw_mod_local::{DeploymentOptions, ImpactKind, PackageLimits};
use common::{fixture, make_mod_archive, prepare_mod};
use std::fs;

#[test]
fn staged_payload_is_hashed_again_before_any_game_write() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (manifest, archive) = make_mod_archive(
        temp.path(),
        "example.staging",
        "1.0.0",
        &[("mod.dll", "BepInEx/plugins/staged.dll", b"verified")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let prepared = prepare_mod(&fixture, &manifest, &archive);
    let tampered_through_path = fs::write(
        prepared.extracted_root().join("BepInEx/plugins/staged.dll"),
        b"tampered after core verification",
    )
    .is_ok();
    let result = fixture
        .manager
        .install(&fixture.game, &[prepared], DeploymentOptions::default());
    if tampered_through_path {
        // Existing-handle/other-OS mutation is detected by copy-stream hash.
        assert!(result.is_err());
        assert!(!fixture.game.join("BepInEx/plugins/staged.dll").exists());
        assert!(fixture
            .manager
            .state(&fixture.game)
            .unwrap()
            .installed_mods
            .is_empty());
    } else {
        // The retained Windows handle itself refuses a new writer/deleter.
        result.unwrap();
        assert_eq!(
            fs::read(fixture.game.join("BepInEx/plugins/staged.dll")).unwrap(),
            b"verified"
        );
    }
}

#[test]
fn shared_files_unknown_files_and_user_edits_uninstall_correctly() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (manifest_a, zip_a) = make_mod_archive(
        temp.path(),
        "example.alpha",
        "1.0.0",
        &[
            (
                "payload/alpha.dll",
                "BepInEx/plugins/alpha.dll",
                b"alpha-v1",
            ),
            (
                "payload/shared.dll",
                "BepInEx/plugins/shared.dll",
                b"shared-v1",
            ),
        ],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let (manifest_b, zip_b) = make_mod_archive(
        temp.path(),
        "example.beta",
        "1.0.0",
        &[
            ("payload/beta.dll", "BepInEx/plugins/beta.dll", b"beta-v1"),
            (
                "payload/shared.dll",
                "BepInEx/plugins/shared.dll",
                b"shared-v1",
            ),
        ],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let package_a = prepare_mod(&fixture, &manifest_a, &zip_a);
    let package_b = prepare_mod(&fixture, &manifest_b, &zip_b);
    fixture
        .manager
        .install(
            &fixture.game,
            &[package_a, package_b],
            DeploymentOptions::default(),
        )
        .unwrap();
    let plugins = fixture.game.join("BepInEx/plugins");
    fs::write(plugins.join("unknown-user-file.txt"), b"keep me").unwrap();
    fs::write(plugins.join("alpha.dll"), b"user modified").unwrap();
    fs::write(plugins.join("shared.dll"), b"user changed shared").unwrap();
    assert!(fixture
        .manager
        .mod_health(&fixture.game, "example.alpha")
        .unwrap()
        .modified()
        .contains(&"BepInEx/plugins/alpha.dll"));

    let plan = fixture
        .manager
        .plan_uninstall(&fixture.game, "example.alpha")
        .unwrap();
    assert!(plan.impacts.iter().any(|impact| {
        impact.relative_path == "BepInEx/plugins/alpha.dll" && impact.kind == ImpactKind::Remove
    }));
    fixture
        .manager
        .uninstall(&fixture.game, "example.alpha")
        .unwrap();
    assert!(
        !plugins.join("alpha.dll").exists(),
        "modified owned files must be fully removed"
    );
    assert_eq!(
        fs::read(plugins.join("shared.dll")).unwrap(),
        b"user changed shared",
        "a remaining mod's shared path survives even when its bytes are modified"
    );
    assert_eq!(
        fs::read(plugins.join("unknown-user-file.txt")).unwrap(),
        b"keep me"
    );
    let state = fixture.manager.state(&fixture.game).unwrap();
    assert!(!state.installed_mods.contains_key("example.alpha"));
    assert!(state.installed_mods.contains_key("example.beta"));
    fs::remove_file(plugins.join("beta.dll")).unwrap();
    assert!(fixture
        .manager
        .mod_health(&fixture.game, "example.beta")
        .unwrap()
        .missing()
        .contains(&"BepInEx/plugins/beta.dll"));
}

#[test]
fn conflicting_overwrite_defaults_to_error_and_uninstall_restores_previous() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let path = "BepInEx/plugins/example.dll";
    let (first_manifest, first_zip) = make_mod_archive(
        temp.path(),
        "example.first",
        "1.0.0",
        &[("first.dll", path, b"first")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let (second_manifest, second_zip) = make_mod_archive(
        temp.path(),
        "example.second",
        "2.0.0",
        &[("second.dll", path, b"second")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let first = prepare_mod(&fixture, &first_manifest, &first_zip);
    let second = prepare_mod(&fixture, &second_manifest, &second_zip);
    let plan = fixture
        .manager
        .plan_install(
            &fixture.game,
            &[first, second],
            &DeploymentOptions::default(),
        )
        .unwrap();
    assert_eq!(plan.conflicts, vec![path]);
    let first = prepare_mod(&fixture, &first_manifest, &first_zip);
    let second = prepare_mod(&fixture, &second_manifest, &second_zip);
    assert!(fixture
        .manager
        .install(
            &fixture.game,
            &[first, second],
            DeploymentOptions::default()
        )
        .is_err());
    assert!(!fixture.game.join(path).exists());

    let first = prepare_mod(&fixture, &first_manifest, &first_zip);
    let second = prepare_mod(&fixture, &second_manifest, &second_zip);
    fixture
        .manager
        .install(
            &fixture.game,
            &[first, second],
            DeploymentOptions {
                allow_overwrite: true,
            },
        )
        .unwrap();
    assert_eq!(fs::read(fixture.game.join(path)).unwrap(), b"second");
    assert!(fixture
        .manager
        .mod_health(&fixture.game, "example.first")
        .unwrap()
        .conflicting()
        .contains(&path));
    fixture
        .manager
        .uninstall(&fixture.game, "example.second")
        .unwrap();
    assert_eq!(fs::read(fixture.game.join(path)).unwrap(), b"first");
    assert!(fixture
        .manager
        .mod_health(&fixture.game, "example.first")
        .unwrap()
        .is_healthy());
}

#[test]
fn exclusive_directory_is_the_only_unknown_cleanup_boundary() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (manifest, archive) = make_mod_archive(
        temp.path(),
        "example.exclusive",
        "1.0.0",
        &[("mod.dll", "BepInEx/plugins/exclusive/mod.dll", b"mod")],
        vec!["BepInEx/plugins/exclusive".into()],
        &fixture.assembly_sha256,
    );
    let package = prepare_mod(&fixture, &manifest, &archive);
    fixture
        .manager
        .install(&fixture.game, &[package], DeploymentOptions::default())
        .unwrap();
    fs::write(
        fixture.game.join("BepInEx/plugins/exclusive/cache.tmp"),
        b"old cache",
    )
    .unwrap();
    fs::write(
        fixture.game.join("BepInEx/plugins/keep.tmp"),
        b"shared unknown",
    )
    .unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.txt"), b"must not be deleted").unwrap();
    let junction = fixture.game.join("BepInEx/plugins/exclusive/subdir-link");
    #[cfg(windows)]
    let junction_status = std::process::Command::new("pwsh")
        .args([
            "-NoProfile",
            "-Command",
            "New-Item -ItemType Junction -Path $env:ANNW_JUNCTION_LINK -Target $env:ANNW_JUNCTION_TARGET -ErrorAction Stop | Out-Null",
        ])
        .env("ANNW_JUNCTION_LINK", &junction)
        .env("ANNW_JUNCTION_TARGET", outside.path())
        .status()
        .unwrap();
    #[cfg(windows)]
    assert!(junction_status.success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &junction).unwrap();
    assert!(fixture
        .manager
        .plan_uninstall(&fixture.game, "example.exclusive")
        .is_err());
    assert_eq!(
        fs::read(outside.path().join("secret.txt")).unwrap(),
        b"must not be deleted"
    );
    assert!(fixture
        .game
        .join("BepInEx/plugins/exclusive/mod.dll")
        .is_file());
    fs::remove_dir(&junction).unwrap();
    fixture
        .manager
        .uninstall(&fixture.game, "example.exclusive")
        .unwrap();
    assert!(!fixture
        .game
        .join("BepInEx/plugins/exclusive/cache.tmp")
        .exists());
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/keep.tmp")).unwrap(),
        b"shared unknown"
    );
}

#[test]
fn removing_middle_override_layer_reconnects_restore_history() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let path = "BepInEx/plugins/layered.dll";
    let mut packages = Vec::new();
    let mut manifest_data = Vec::new();
    for (id, bytes) in [
        ("example.layera", b"layer A".as_slice()),
        ("example.layerb", b"layer B".as_slice()),
        ("example.layerc", b"layer C".as_slice()),
    ] {
        let (manifest, archive) = make_mod_archive(
            temp.path(),
            id,
            "1.0.0",
            &[("payload.dll", path, bytes)],
            Vec::new(),
            &fixture.assembly_sha256,
        );
        packages.push(prepare_mod(&fixture, &manifest, &archive));
        manifest_data.push((manifest, archive));
    }
    fixture
        .manager
        .install(
            &fixture.game,
            &packages,
            DeploymentOptions {
                allow_overwrite: true,
            },
        )
        .unwrap();
    drop(packages);
    assert_eq!(fs::read(fixture.game.join(path)).unwrap(), b"layer C");
    fixture
        .manager
        .uninstall(&fixture.game, "example.layerb")
        .unwrap();
    assert_eq!(fs::read(fixture.game.join(path)).unwrap(), b"layer C");
    fixture
        .manager
        .uninstall(&fixture.game, "example.layerc")
        .unwrap();
    assert_eq!(fs::read(fixture.game.join(path)).unwrap(), b"layer A");
    fixture
        .manager
        .uninstall(&fixture.game, "example.layera")
        .unwrap();
    assert!(!fixture.game.join(path).exists());
    // Keep the source fixtures alive as evidence that restoration came from backups,
    // not by reading or downloading any original archive.
    drop(manifest_data);
}

#[test]
fn old_cached_packages_are_available_offline() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (v1, v1_archive) = make_mod_archive(
        temp.path(),
        "example.offline",
        "1.0.0",
        &[("mod.dll", "BepInEx/plugins/offline.dll", b"offline v1")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let (v2, v2_archive) = make_mod_archive(
        temp.path(),
        "example.offline",
        "2.0.0",
        &[("mod.dll", "BepInEx/plugins/offline.dll", b"offline v2")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let _cached_v1 = prepare_mod(&fixture, &v1, &v1_archive);
    let upgraded = prepare_mod(&fixture, &v2, &v2_archive);
    fixture
        .manager
        .install(&fixture.game, &[upgraded], DeploymentOptions::default())
        .unwrap();
    fs::remove_file(&v1_archive).unwrap();
    fs::remove_file(&v2_archive).unwrap();
    let rollback = fixture
        .manager
        .prepare_mod_cached(
            &v1,
            common::sha_bytes(&serde_json::to_vec(&v1).unwrap()),
            &PackageLimits::default(),
        )
        .unwrap();
    fixture
        .manager
        .install(&fixture.game, &[rollback], DeploymentOptions::default())
        .unwrap();
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/offline.dll")).unwrap(),
        b"offline v1"
    );
    assert_eq!(
        fixture.manager.state(&fixture.game).unwrap().installed_mods["example.offline"].version,
        "1.0.0"
    );
}
