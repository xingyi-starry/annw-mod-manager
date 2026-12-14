mod common;

use annw_mod_core::{ModConflict, ModDependency, RuntimeRequirement};
use annw_mod_local::{DeploymentOptions, ExpectedFile, InstalledRuntime, LocalError};
use common::{fixture, make_mod_archive, prepare_mod, sha_bytes};
use std::fs;

#[test]
fn history_is_bound_to_the_exact_upgrade_and_overwrite_action() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let target = "BepInEx/plugins/history-binding.dll";
    let (a1, a1_zip) = make_mod_archive(
        temp.path(),
        "example.history",
        "1.0.0",
        &[("a.dll", target, b"a1")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let a1 = prepare_mod(&fixture, &a1, &a1_zip);
    fixture
        .manager
        .install(&fixture.game, &[a1], DeploymentOptions::default())
        .unwrap();
    let (a2, a2_zip) = make_mod_archive(
        temp.path(),
        "example.history",
        "2.0.0",
        &[("a.dll", target, b"a2")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let (b, b_zip) = make_mod_archive(
        temp.path(),
        "example.other",
        "1.0.0",
        &[("b.dll", target, b"b")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let a2_package = prepare_mod(&fixture, &a2, &a2_zip);
    let b_package = prepare_mod(&fixture, &b, &b_zip);
    fixture
        .manager
        .install(
            &fixture.game,
            &[a2_package, b_package],
            DeploymentOptions {
                allow_overwrite: true,
            },
        )
        .unwrap();
    let key = fixture.manager.instance_key(&fixture.game);
    let state = fixture.manager.state(&fixture.game).unwrap();
    let history = state
        .overwrite_history
        .iter()
        .find(|history| history.owner_mod_id == "example.other")
        .unwrap();
    assert_eq!(history.relative_path, target);
    assert_eq!(history.sha256.as_deref(), Some(sha_bytes(b"a2").as_str()));
    assert!(fixture
        .manager
        .store()
        .instance_dir(&key)
        .join(history.backup_file.as_ref().unwrap())
        .is_file());
    fixture
        .manager
        .uninstall(&fixture.game, "example.other")
        .unwrap();
    assert_eq!(fs::read(fixture.game.join(target)).unwrap(), b"a2");
    fixture
        .manager
        .uninstall(&fixture.game, "example.history")
        .unwrap();
    assert!(!fixture.game.join(target).exists());
}

#[test]
fn required_dependencies_are_enforced_and_optional_declarations_are_rejected() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (dependency_manifest, dependency_zip) = make_mod_archive(
        temp.path(),
        "example.dependency",
        "2.0.0",
        &[("dep.dll", "BepInEx/plugins/dependency.dll", b"dependency")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let (mut root, root_zip) = make_mod_archive(
        temp.path(),
        "example.required",
        "1.0.0",
        &[("root.dll", "BepInEx/plugins/required.dll", b"root")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    root.dependencies = vec![ModDependency {
        mod_id: "example.dependency".parse().unwrap(),
        version: "^1.0.0".parse().unwrap(),
        optional: false,
    }];
    let package = prepare_mod(&fixture, &root, &root_zip);
    let error = fixture
        .manager
        .install(&fixture.game, &[package], DeploymentOptions::default())
        .unwrap_err();
    assert!(matches!(&error, LocalError::Dependency(_)));
    root.dependencies[0].optional = true;
    assert!(root.validate().is_err());
    root.dependencies[0].optional = false;
    let dependency_package = prepare_mod(&fixture, &dependency_manifest, &dependency_zip);
    let package = prepare_mod(&fixture, &root, &root_zip);
    assert!(fixture
        .manager
        .install(
            &fixture.game,
            &[dependency_package, package],
            DeploymentOptions::default()
        )
        .is_err());
    assert!(!fixture.game.join("BepInEx/plugins/required.dll").exists());
    assert!(fixture
        .manager
        .state(&fixture.game)
        .unwrap()
        .installed_mods
        .is_empty());

    root.dependencies[0].version = ">=2.0.0".parse::<annw_mod_core::VersionRange>().unwrap();
    root.dependencies[0].optional = false;
    let dependency_package = prepare_mod(&fixture, &dependency_manifest, &dependency_zip);
    let package = prepare_mod(&fixture, &root, &root_zip);
    fixture
        .manager
        .install(
            &fixture.game,
            &[dependency_package, package],
            DeploymentOptions::default(),
        )
        .unwrap();
    let key = fixture.manager.instance_key(&fixture.game);
    let saved = fixture
        .manager
        .store()
        .instance_dir(&key)
        .join("requirements.json");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(saved).unwrap()).unwrap();
    assert!(saved["mods"]["example.required"]["dependencies"][0]
        .get("optional")
        .is_none());
}

#[test]
fn batch_upgrade_changes_dependent_and_dependency_in_one_transaction() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    for version in ["1.0.0", "2.0.0"] {
        let (library, library_zip) = make_mod_archive(
            temp.path(),
            "example.library",
            version,
            &[(
                "library.dll",
                "BepInEx/plugins/library.dll",
                version.as_bytes(),
            )],
            Vec::new(),
            &fixture.assembly_sha256,
        );
        let (mut consumer, consumer_zip) = make_mod_archive(
            temp.path(),
            "example.consumer",
            version,
            &[(
                "consumer.dll",
                "BepInEx/plugins/consumer.dll",
                version.as_bytes(),
            )],
            Vec::new(),
            &fixture.assembly_sha256,
        );
        consumer.dependencies = vec![ModDependency {
            mod_id: "example.library".parse().unwrap(),
            version: format!("={version}").parse().unwrap(),
            optional: false,
        }];
        if version == "2.0.0" {
            let library_only = prepare_mod(&fixture, &library, &library_zip);
            assert!(fixture
                .manager
                .install(&fixture.game, &[library_only], DeploymentOptions::default())
                .is_err());
            assert_eq!(
                fs::read(fixture.game.join("BepInEx/plugins/library.dll")).unwrap(),
                b"1.0.0"
            );
        }
        let library = prepare_mod(&fixture, &library, &library_zip);
        let consumer = prepare_mod(&fixture, &consumer, &consumer_zip);
        let receipt = fixture
            .manager
            .install(
                &fixture.game,
                &[consumer, library],
                DeploymentOptions::default(),
            )
            .unwrap();
        assert_eq!(receipt.installed_mods.len(), 2);
    }
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/library.dll")).unwrap(),
        b"2.0.0"
    );
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/consumer.dll")).unwrap(),
        b"2.0.0"
    );
}

#[test]
fn installed_conflicts_guid_are_gates_and_runtime_mismatch_warns() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (mut victim, victim_zip) = make_mod_archive(
        temp.path(),
        "example.victim",
        "1.0.0",
        &[("victim.dll", "BepInEx/plugins/victim.dll", b"victim")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    victim.plugin_guids = vec!["same.guid".into()];
    let victim = prepare_mod(&fixture, &victim, &victim_zip);
    fixture
        .manager
        .install(&fixture.game, &[victim], DeploymentOptions::default())
        .unwrap();

    let (mut incompatible, incompatible_zip) = make_mod_archive(
        temp.path(),
        "example.incompatible",
        "1.0.0",
        &[("bad.dll", "BepInEx/plugins/incompatible.dll", b"bad")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    incompatible.conflicts = vec![ModConflict {
        mod_id: "example.victim".parse().unwrap(),
        version: "*".parse().unwrap(),
    }];
    incompatible.plugin_guids = vec!["same.guid".into()];
    incompatible.runtime = Some(RuntimeRequirement {
        bepinex_version: "^5.4.23.5".parse().unwrap(),
    });

    let conflict_package = prepare_mod(&fixture, &incompatible, &incompatible_zip);
    let error = fixture
        .manager
        .install(
            &fixture.game,
            &[conflict_package],
            DeploymentOptions::default(),
        )
        .unwrap_err();
    assert!(
        matches!(&error, LocalError::Dependency(_)) && error.to_string().contains("conflicts"),
        "{error}"
    );
    assert!(!fixture
        .game
        .join("BepInEx/plugins/incompatible.dll")
        .exists());

    // Modify the manifest, not an already prepared payload, then prepare that
    // distinct manifest again with its own exact manifest hash.
    incompatible.conflicts.clear();
    incompatible.runtime = None;
    let guid_package = prepare_mod(&fixture, &incompatible, &incompatible_zip);
    let error = fixture
        .manager
        .install(&fixture.game, &[guid_package], DeploymentOptions::default())
        .unwrap_err();
    assert!(
        matches!(&error, LocalError::Dependency(_))
            && error.to_string().contains("plugin GUID same.guid"),
        "{error}"
    );

    incompatible.plugin_guids.clear();
    incompatible.runtime = Some(RuntimeRequirement {
        bepinex_version: "^5.4.23.5".parse().unwrap(),
    });
    install_older_runtime_ledger(&fixture);
    let runtime_package = prepare_mod(&fixture, &incompatible, &incompatible_zip);
    let plan = fixture
        .manager
        .plan_install(
            &fixture.game,
            &[runtime_package],
            &DeploymentOptions::default(),
        )
        .unwrap();
    assert!(
        plan.compatibility_warnings
            .iter()
            .any(|warning| { warning.contains("^5.4.23.5") && warning.contains("5.4.22") }),
        "warnings: {:?}",
        plan.compatibility_warnings
    );
    let runtime_package = prepare_mod(&fixture, &incompatible, &incompatible_zip);
    fixture
        .manager
        .install(
            &fixture.game,
            &[runtime_package],
            DeploymentOptions::default(),
        )
        .unwrap();
    assert!(fixture
        .manager
        .state(&fixture.game)
        .unwrap()
        .installed_mods
        .contains_key("example.incompatible"));

    // Missing runtime is not an ordinary mismatch and must remain an error.
    let mut state = fixture.manager.state(&fixture.game).unwrap();
    state.runtime = None;
    let key = fixture.manager.instance_key(&fixture.game);
    fixture.manager.store().save_instance(&key, &state).unwrap();
    let missing_runtime_package = prepare_mod(&fixture, &incompatible, &incompatible_zip);
    let error = fixture
        .manager
        .install(
            &fixture.game,
            &[missing_runtime_package],
            DeploymentOptions::default(),
        )
        .unwrap_err();
    assert!(
        matches!(&error, LocalError::Dependency(_)) && error.to_string().contains("no runtime"),
        "{error}"
    );
    assert!(fixture
        .manager
        .mod_health(&fixture.game, "example.victim")
        .unwrap()
        .is_healthy());
}

fn install_older_runtime_ledger(fixture: &common::Fixture) {
    let bytes = b"runtime test bytes";
    fs::write(fixture.game.join("winhttp.dll"), bytes).unwrap();
    let file = ExpectedFile {
        archive_path: "winhttp.dll".into(),
        install_path: "winhttp.dll".into(),
        size: bytes.len() as u64,
        sha256: sha_bytes(bytes),
        identity: true,
    };
    let mut state = fixture.manager.state(&fixture.game).unwrap();
    state.runtime = Some(InstalledRuntime {
        runtime_id: "bepinex".into(),
        version: "5.4.22".into(),
        manifest_sha256: "c".repeat(64),
        archive_sha256: "d".repeat(64),
        expected_files: [("winhttp.dll".to_string(), file)].into_iter().collect(),
        installed_at: time::OffsetDateTime::now_utc(),
    });
    let key = fixture.manager.instance_key(&fixture.game);
    fixture.manager.store().save_instance(&key, &state).unwrap();
}
