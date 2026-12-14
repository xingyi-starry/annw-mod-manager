mod common;

use annw_mod_core::{ModConflict, ModManifest};
use annw_mod_local::{adopt_manual_installation, DeploymentOptions, LocalError, RegisteredVersion};
use common::{fixture, make_mod_archive, prepare_mod, sha_bytes};
use std::fs;
use std::path::Path;

fn manifest_sha(manifest: &ModManifest) -> String {
    sha_bytes(&serde_json::to_vec(manifest).unwrap())
}

fn registered(
    directory: &Path,
    assembly: &str,
    version: &str,
    bytes: &[u8],
    identity: bool,
) -> RegisteredVersion {
    let plugin = if identity {
        "BepInEx/plugins/example.adopt.dll"
    } else {
        "BepInEx/plugins/shared.dll"
    };
    let (manifest, _) = make_mod_archive(
        directory,
        "example.adopt",
        version,
        &[
            ("payload/identity.dll", plugin, bytes),
            (
                "payload/config.cfg",
                "BepInEx/config/example.adopt.cfg",
                b"cfg1",
            ),
        ],
        Vec::new(),
        assembly,
    );
    let manifest_sha256 = manifest_sha(&manifest);
    RegisteredVersion {
        manifest,
        manifest_sha256,
    }
}

fn adopt(
    root: &Path,
    selected: &RegisteredVersion,
    candidates: &[RegisteredVersion],
) -> annw_mod_local::Result<annw_mod_local::InstalledMod> {
    adopt_manual_installation(
        root,
        &selected.manifest,
        selected.manifest_sha256.clone(),
        candidates,
    )
}

#[test]
fn adoption_requires_exact_unique_complete_identity_match_and_never_writes() {
    let fixture = fixture();
    fs::create_dir_all(fixture.game.join("BepInEx/plugins")).unwrap();
    fs::create_dir_all(fixture.game.join("BepInEx/config")).unwrap();
    fs::write(
        fixture.game.join("BepInEx/plugins/example.adopt.dll"),
        b"version one",
    )
    .unwrap();
    fs::write(
        fixture.game.join("BepInEx/config/example.adopt.cfg"),
        b"cfg1",
    )
    .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let selected = registered(
        temp.path(),
        &fixture.assembly_sha256,
        "1.0.0",
        b"version one",
        true,
    );
    let before = fs::read(fixture.game.join("BepInEx/plugins/example.adopt.dll")).unwrap();
    assert!(adopt(
        &fixture.game,
        &selected,
        &[
            selected.clone(),
            registered(
                temp.path(),
                &fixture.assembly_sha256,
                "2.0.0",
                b"other",
                true
            )
        ]
    )
    .is_ok());
    assert!(adopt(
        &fixture.game,
        &selected,
        &[
            selected.clone(),
            registered(
                temp.path(),
                &fixture.assembly_sha256,
                "1.0.1",
                b"version one",
                true
            ),
        ]
    )
    .is_err());
    let absent = registered(
        temp.path(),
        &fixture.assembly_sha256,
        "1.0.0",
        b"different",
        true,
    );
    assert!(adopt(&fixture.game, &absent, std::slice::from_ref(&absent)).is_err());
    let generic_shared = registered(
        temp.path(),
        &fixture.assembly_sha256,
        "1.0.0",
        b"version one",
        false,
    );
    assert!(adopt(
        &fixture.game,
        &generic_shared,
        std::slice::from_ref(&generic_shared)
    )
    .is_err());
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/example.adopt.dll")).unwrap(),
        before
    );
    fs::remove_file(fixture.game.join("BepInEx/config/example.adopt.cfg")).unwrap();
    assert!(adopt(&fixture.game, &selected, std::slice::from_ref(&selected)).is_err());
}

#[test]
fn adopted_rules_block_later_conflicts_and_plugin_guid_collisions() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let mut adopted = registered(
        temp.path(),
        &fixture.assembly_sha256,
        "1.0.0",
        b"manual",
        true,
    );
    adopted.manifest.plugin_guids = vec!["manual.guid".into()];
    adopted.manifest_sha256 = manifest_sha(&adopted.manifest);
    fs::create_dir_all(fixture.game.join("BepInEx/plugins")).unwrap();
    fs::create_dir_all(fixture.game.join("BepInEx/config")).unwrap();
    fs::write(
        fixture.game.join("BepInEx/plugins/example.adopt.dll"),
        b"manual",
    )
    .unwrap();
    fs::write(
        fixture.game.join("BepInEx/config/example.adopt.cfg"),
        b"cfg1",
    )
    .unwrap();
    let before = fs::read(fixture.game.join("BepInEx/plugins/example.adopt.dll")).unwrap();
    fixture
        .manager
        .adopt(
            &fixture.game,
            &adopted.manifest,
            adopted.manifest_sha256.clone(),
            &[adopted.clone()],
        )
        .unwrap();
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/example.adopt.dll")).unwrap(),
        before
    );

    let (mut conflicting, zip) = make_mod_archive(
        temp.path(),
        "example.conflicting",
        "1.0.0",
        &[("b.dll", "BepInEx/plugins/b.dll", b"b")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    conflicting.conflicts = vec![ModConflict {
        mod_id: "example.adopt".parse().unwrap(),
        version: "*".parse().unwrap(),
    }];
    let package = prepare_mod(&fixture, &conflicting, &zip);
    assert!(matches!(
        fixture
            .manager
            .install(&fixture.game, &[package], DeploymentOptions::default()),
        Err(LocalError::Dependency(_))
    ));
    conflicting.conflicts.clear();
    conflicting.plugin_guids = vec!["MANUAL.GUID".into()];
    let package = prepare_mod(&fixture, &conflicting, &zip);
    assert!(matches!(
        fixture
            .manager
            .install(&fixture.game, &[package], DeploymentOptions::default()),
        Err(LocalError::Dependency(_))
    ));
    assert!(!fixture.game.join("BepInEx/plugins/b.dll").exists());
}

#[test]
fn legacy_state_without_rules_fails_closed() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (legacy, zip) = make_mod_archive(
        temp.path(),
        "example.legacy",
        "1.0.0",
        &[("a.dll", "BepInEx/plugins/legacy.dll", b"a")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let package = prepare_mod(&fixture, &legacy, &zip);
    fixture
        .manager
        .install(&fixture.game, &[package], DeploymentOptions::default())
        .unwrap();
    let key = fixture.manager.instance_key(&fixture.game);
    fs::remove_file(
        fixture
            .manager
            .store()
            .instance_dir(&key)
            .join("requirements.json"),
    )
    .unwrap();
    let (other, zip) = make_mod_archive(
        temp.path(),
        "example.other",
        "1.0.0",
        &[("b.dll", "BepInEx/plugins/other.dll", b"b")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let package = prepare_mod(&fixture, &other, &zip);
    let error = fixture
        .manager
        .install(&fixture.game, &[package], DeploymentOptions::default())
        .unwrap_err();
    assert!(matches!(error, LocalError::Dependency(_)));
    assert!(!fixture.game.join("BepInEx/plugins/other.dll").exists());
}
