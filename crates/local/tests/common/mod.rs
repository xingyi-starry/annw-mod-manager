#![allow(dead_code)]

use annw_mod_core::{
    Artifact, GameRequirement, ManifestKind, ModManifest, ModMetadata, PackageVersion, PayloadFile,
};
use annw_mod_local::{LocalManager, PackageLimits, PreparedPackage};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;

pub struct Fixture {
    _data: TempDir,
    _game: TempDir,
    pub game: PathBuf,
    pub manager: LocalManager,
    pub assembly_sha256: String,
}

impl Fixture {
    pub fn new() -> Self {
        fixture()
    }
}

pub fn fixture() -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let game_temp = tempfile::tempdir().unwrap();
    let game = game_temp.path().to_path_buf();
    make_game_root(&game);
    let assembly_sha256 =
        sha_bytes(&fs::read(game.join("AnnW_Data/Managed/Assembly-CSharp.dll")).unwrap());
    let manager = LocalManager::bootstrap(data.path()).unwrap();
    Fixture {
        _data: data,
        _game: game_temp,
        game,
        manager,
        assembly_sha256,
    }
}

pub fn make_game_root(root: &Path) {
    for (path, bytes) in [
        ("AnnW.exe", b"game".as_slice()),
        (
            "AnnW_Data/Managed/Assembly-CSharp.dll",
            b"assembly-v1".as_slice(),
        ),
        (
            "MonoBleedingEdge/EmbedRuntime/mono-2.0-bdwgc.dll",
            b"mono".as_slice(),
        ),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

pub fn sha_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn make_mod_archive(
    directory: &Path,
    id: &str,
    version: &str,
    files: &[(&str, &str, &[u8])],
    exclusive_directories: Vec<String>,
    game_assembly_sha256: &str,
) -> (ModManifest, PathBuf) {
    let archive = directory.join(format!("{id}-{version}.zip"));
    let file = File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let mut payload = Vec::new();
    for (archive_path, install_path, bytes) in files {
        writer
            .start_file(*archive_path, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
        payload.push(PayloadFile {
            archive_path: (*archive_path).to_string(),
            install_path: (*install_path).to_string(),
            size: bytes.len() as u64,
            sha256: sha_bytes(bytes).parse().unwrap(),
        });
    }
    writer.finish().unwrap();
    let zip = fs::read(&archive).unwrap();
    let artifact = Artifact {
        urls: vec![format!("https://example.invalid/{id}-{version}.zip")],
        size: zip.len() as u64,
        sha256: sha_bytes(&zip).parse().unwrap(),
    };
    let manifest = ModManifest {
        schema_version: 1,
        kind: ManifestKind::Mod,
        mod_metadata: ModMetadata {
            id: id.parse().unwrap(),
            name: id.to_string(),
            version: version.parse::<PackageVersion>().unwrap(),
            description: "synthetic test package".into(),
            authors: vec!["test".into()],
            license: "MIT".into(),
            homepage: None,
        },
        game: GameRequirement {
            game_id: GameRequirement::EXPECTED_GAME_ID.into(),
            steam_app_id: GameRequirement::EXPECTED_STEAM_APP_ID,
            assembly_sha256: vec![game_assembly_sha256.parse().unwrap()],
            display_version: None,
        },
        runtime: None,
        dependencies: Vec::new(),
        conflicts: Vec::new(),
        artifact,
        files: payload,
        plugin_guids: Vec::new(),
        exclusive_directories,
    };
    manifest.validate().unwrap();
    (manifest, archive)
}

pub fn prepare_mod(fixture: &Fixture, manifest: &ModManifest, archive: &Path) -> PreparedPackage {
    let imported = fixture
        .manager
        .store()
        .import_artifact(archive, &manifest.artifact.sha256.to_string())
        .unwrap();
    assert_eq!(
        imported,
        fixture
            .manager
            .store()
            .artifact(&manifest.artifact.sha256.to_string())
            .unwrap()
            .unwrap()
    );
    fixture
        .manager
        .prepare_mod_cached(
            manifest,
            sha_bytes(&serde_json::to_vec(manifest).unwrap()),
            &PackageLimits::default(),
        )
        .unwrap()
}
