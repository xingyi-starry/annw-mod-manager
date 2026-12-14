mod common;

use annw_mod_core::{
    Artifact, GameRequirement, ManifestKind, PayloadFile, RuntimeManifest, RuntimeMetadata,
};
use annw_mod_local::{DeploymentOptions, PackageLimits, PreparedPackage};
use common::{fixture, make_mod_archive, prepare_mod, sha_bytes};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use zip::write::SimpleFileOptions;

fn runtime_archive(
    directory: &Path,
    version: &str,
    extra_core: bool,
    assembly: &str,
) -> (RuntimeManifest, std::path::PathBuf) {
    let archive = directory.join(format!("bepinex-{version}.zip"));
    let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
    let mut entries = vec![
        ("winhttp.dll", "winhttp.dll", b"doorstop winhttp".as_slice()),
        (
            "doorstop_config.ini",
            "doorstop_config.ini",
            b"[General]\nenabled=true".as_slice(),
        ),
        (".doorstop_version", ".doorstop_version", version.as_bytes()),
        (
            "BepInEx/core/BepInEx.dll",
            "BepInEx/core/BepInEx.dll",
            b"bepinex core".as_slice(),
        ),
    ];
    if extra_core {
        entries.push(("BepInEx/core/old.dll", "BepInEx/core/old.dll", b"obsolete"));
    }
    let mut payload = Vec::new();
    for (archive_path, install_path, bytes) in entries {
        writer
            .start_file(archive_path, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
        payload.push(PayloadFile {
            archive_path: archive_path.into(),
            install_path: install_path.into(),
            size: bytes.len() as u64,
            sha256: sha_bytes(bytes).parse().unwrap(),
        });
    }
    writer
        .start_file("changelog.txt", SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"ignored upstream documentation").unwrap();
    writer.finish().unwrap();
    let zip = fs::read(&archive).unwrap();
    let manifest = RuntimeManifest {
        schema_version: 1,
        kind: ManifestKind::Runtime,
        runtime: RuntimeMetadata {
            id: "bepinex".into(),
            name: "BepInEx".into(),
            version: version.parse().unwrap(),
            description: "official runtime fixture".into(),
            homepage: None,
        },
        game: GameRequirement {
            game_id: GameRequirement::EXPECTED_GAME_ID.into(),
            steam_app_id: GameRequirement::EXPECTED_STEAM_APP_ID,
            assembly_sha256: vec![assembly.parse().unwrap()],
            display_version: None,
        },
        artifact: Artifact {
            urls: vec!["https://example.invalid/bepinex.zip".into()],
            size: zip.len() as u64,
            sha256: sha_bytes(&zip).parse().unwrap(),
        },
        files: payload,
        ignored_archive_entries: vec!["changelog.txt".into()],
    };
    manifest.validate().unwrap();
    (manifest, archive)
}

fn prepare_runtime(
    fixture: &common::Fixture,
    manifest: &RuntimeManifest,
    archive: &Path,
) -> PreparedPackage {
    fixture
        .manager
        .store()
        .import_artifact(archive, &manifest.artifact.sha256.to_string())
        .unwrap();
    fixture
        .manager
        .prepare_runtime_cached(
            manifest,
            sha_bytes(&serde_json::to_vec(manifest).unwrap()),
            &PackageLimits::default(),
        )
        .unwrap()
}

#[test]
fn unmanaged_runtime_overwrite_is_explicit_and_restored() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    fs::write(fixture.game.join("winhttp.dll"), b"preexisting doorstop").unwrap();
    let (manifest, archive) =
        runtime_archive(temp.path(), "5.4.23.5", false, &fixture.assembly_sha256);
    let prepared = prepare_runtime(&fixture, &manifest, &archive);
    assert!(fixture
        .manager
        .install(&fixture.game, &[prepared], DeploymentOptions::default())
        .is_err());
    let prepared = prepare_runtime(&fixture, &manifest, &archive);
    fixture
        .manager
        .install(
            &fixture.game,
            &[prepared],
            DeploymentOptions {
                allow_overwrite: true,
            },
        )
        .unwrap();
    fixture.manager.uninstall_runtime(&fixture.game).unwrap();
    assert_eq!(
        fs::read(fixture.game.join("winhttp.dll")).unwrap(),
        b"preexisting doorstop"
    );
    assert!(!fixture.game.join("doorstop_config.ini").exists());
}

#[test]
fn runtime_install_upgrade_uninstall_is_independent_from_mods() {
    let fixture = fixture();
    let temp = tempfile::tempdir().unwrap();
    let (runtime, runtime_zip) =
        runtime_archive(temp.path(), "5.4.23.5", true, &fixture.assembly_sha256);
    let (mod_manifest, mod_zip) = make_mod_archive(
        temp.path(),
        "example.runtimeuser",
        "1.0.0",
        &[("mod.dll", "BepInEx/plugins/runtime-user.dll", b"plugin")],
        Vec::new(),
        &fixture.assembly_sha256,
    );
    let runtime = prepare_runtime(&fixture, &runtime, &runtime_zip);
    let plugin = prepare_mod(&fixture, &mod_manifest, &mod_zip);
    // Deliberately put mod first: the manager orders runtime before it.
    fixture
        .manager
        .install(
            &fixture.game,
            &[plugin, runtime],
            DeploymentOptions::default(),
        )
        .unwrap();
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/core/old.dll")).unwrap(),
        b"obsolete"
    );
    assert!(!fixture.game.join("changelog.txt").exists());

    let (runtime2, runtime2_zip) =
        runtime_archive(temp.path(), "5.4.24", false, &fixture.assembly_sha256);
    let runtime2 = prepare_runtime(&fixture, &runtime2, &runtime2_zip);
    fixture
        .manager
        .install(&fixture.game, &[runtime2], DeploymentOptions::default())
        .unwrap();
    assert!(!fixture.game.join("BepInEx/core/old.dll").exists());

    fs::write(fixture.game.join("winhttp.dll"), b"user modified runtime").unwrap();
    fixture.manager.uninstall_runtime(&fixture.game).unwrap();
    assert!(!fixture.game.join("winhttp.dll").exists());
    assert_eq!(
        fs::read(fixture.game.join("BepInEx/plugins/runtime-user.dll")).unwrap(),
        b"plugin"
    );
    assert!(fixture
        .manager
        .state(&fixture.game)
        .unwrap()
        .runtime
        .is_none());
}
