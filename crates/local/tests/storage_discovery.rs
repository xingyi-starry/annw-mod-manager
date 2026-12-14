mod common;

use annw_mod_local::{
    manually_validate_game_root, LocalStore, MetadataCache, Settings, SteamDiscovery,
};
use common::{make_game_root, sha_bytes};
use std::fs;

fn quoted(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn write_library(steamapps: &std::path::Path, name: &str, assembly: &[u8], flags: u32) {
    let root = steamapps.join("common").join(name);
    make_game_root(&root);
    fs::write(root.join("AnnW_Data/Managed/Assembly-CSharp.dll"), assembly).unwrap();
    fs::write(
        steamapps.join("appmanifest_3345550.acf"),
        format!(
            "\"AppState\" {{ \"appid\" \"3345550\" \"installdir\" \"{name}\" \"StateFlags\" \"{flags}\" }}"
        ),
    )
    .unwrap();
}

#[test]
fn discovers_old_and_new_vdf_acf_and_survives_bad_libraries() {
    let temp = tempfile::tempdir().unwrap();
    let primary = temp.path().join("Primary Steam");
    let external = temp.path().join("External Library");
    let old_root = temp.path().join("Old Steam");
    let old_library = temp.path().join("Old Library");
    write_library(
        &external.join("steamapps"),
        "Tactical Annihilation",
        b"new assembly",
        4,
    );
    write_library(
        &old_library.join("steamapps"),
        "Tactical Annihilation",
        b"old assembly",
        0,
    );
    fs::create_dir_all(primary.join("steamapps")).unwrap();
    fs::write(
        primary.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\" {{ \"0\" {{ \"path\" \"{}\" \"apps\" {{ \"3345550\" \"123\" }} }} }}",
            quoted(&external)
        ),
    )
    .unwrap();
    fs::create_dir_all(old_root.join("config")).unwrap();
    fs::write(
        old_root.join("config/libraryfolders.vdf"),
        format!(
            "// old syntax\n\"LibraryFolders\" {{ \"1\" \"{}\" }}",
            quoted(&old_library)
        ),
    )
    .unwrap();
    let bad = temp.path().join("bad");
    fs::create_dir_all(bad.join("steamapps")).unwrap();
    fs::write(
        bad.join("steamapps/libraryfolders.vdf"),
        "\"libraryfolders\" { \"0\" { \"path\"",
    )
    .unwrap();

    let report = SteamDiscovery::default().discover_from_roots(vec![primary, old_root, bad]);
    assert_eq!(report.candidates.len(), 2, "issues: {:?}", report.issues);
    assert!(!report.issues.is_empty());
    assert!(report.candidates.iter().any(|candidate| {
        candidate.assembly_sha256 == sha_bytes(b"new assembly")
            && candidate.state_warning.is_none()
            && candidate.app_id.as_deref() == Some("3345550")
    }));
    assert!(report.candidates.iter().any(|candidate| {
        candidate.assembly_sha256 == sha_bytes(b"old assembly") && candidate.state_warning.is_some()
    }));
    let manual =
        manually_validate_game_root(&external.join("steamapps/common/Tactical Annihilation"))
            .unwrap();
    assert!(!manual.bepinex.installed);
    fs::create_dir_all(external.join("steamapps/common/Tactical Annihilation/BepInEx/core"))
        .unwrap();
    fs::write(
        external.join("steamapps/common/Tactical Annihilation/BepInEx/core/BepInEx.dll"),
        b"bep",
    )
    .unwrap();
    let partial =
        manually_validate_game_root(&external.join("steamapps/common/Tactical Annihilation"))
            .unwrap();
    assert!(partial.bepinex.installed);
    assert!(!partial.bepinex.complete);
}

#[test]
fn store_cache_settings_and_corrupt_artifact_are_safe() {
    let temp = tempfile::tempdir().unwrap();
    let store = LocalStore::bootstrap(temp.path()).unwrap();
    assert_eq!(store.settings().unwrap(), Settings::default());
    let settings = store
        .update_settings(|settings| {
            settings.api_host = Some("https://registry.example.test".into());
            settings.language = Some("zh-CN".into());
            settings.check_app_updates = false;
        })
        .unwrap();
    assert!(!settings.check_app_updates);
    assert!(store
        .save_settings(&Settings {
            api_host: Some("http://insecure.example".into()),
            ..Settings::default()
        })
        .is_err());

    store
        .save_verified_metadata(&MetadataCache {
            index_json: "{\"generation\":7}".into(),
            minisig: "verified-signature".into(),
            etag: Some("\"etag\"".into()),
            generation: 7,
            verified_at: time::OffsetDateTime::now_utc(),
        })
        .unwrap();
    assert_eq!(store.metadata_cache().unwrap().unwrap().generation, 7);

    let source = temp.path().join("artifact.bin");
    let bytes = b"content addressed";
    fs::write(&source, bytes).unwrap();
    let hash = sha_bytes(bytes);
    let cached = store.import_artifact(&source, &hash).unwrap();
    assert_eq!(fs::read(&cached).unwrap(), bytes);
    assert_eq!(store.artifact(&hash).unwrap(), Some(cached.clone()));
    fs::write(&cached, b"corrupt").unwrap();
    assert_eq!(store.artifact(&hash).unwrap(), None);
    assert!(!cached.exists());

    let existing_root = temp.path().join("existing-game");
    fs::create_dir_all(&existing_root).unwrap();
    assert_eq!(
        store.instance_key(&existing_root),
        store.instance_key(&existing_root.join(".")),
        "canonical aliases must share the lock and state"
    );
    let canonical = store.instance_key(std::path::Path::new("game"));
    assert_eq!(canonical.as_str().len(), 64);
    assert!(store.instance_dir(&canonical).ends_with(canonical.as_str()));
}

#[test]
fn steam_rejects_an_installdir_junction_even_with_valid_game_files() {
    #[cfg(windows)]
    {
        let temp = tempfile::tempdir().unwrap();
        let steamapps = temp.path().join("steamapps");
        let outside = temp.path().join("outside");
        fs::create_dir_all(steamapps.join("common")).unwrap();
        make_game_root(&outside);
        let junction = steamapps.join("common/Tactical Annihilation");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&outside)
            .status()
            .unwrap();
        assert!(status.success());
        fs::write(
            steamapps.join("appmanifest_3345550.acf"),
            "\"AppState\" { \"appid\" \"3345550\" \"installdir\" \"Tactical Annihilation\" }",
        )
        .unwrap();
        let report = SteamDiscovery::default().discover_from_roots(vec![temp.path().to_path_buf()]);
        assert!(report.candidates.is_empty());
        assert!(!report.issues.is_empty());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let steamapps = temp.path().join("steamapps");
        let outside = temp.path().join("outside");
        fs::create_dir_all(steamapps.join("common")).unwrap();
        make_game_root(&outside);
        symlink(&outside, steamapps.join("common/Tactical Annihilation")).unwrap();
        fs::write(
            steamapps.join("appmanifest_3345550.acf"),
            "\"AppState\" { \"appid\" \"3345550\" \"installdir\" \"Tactical Annihilation\" }",
        )
        .unwrap();
        let report = SteamDiscovery::default().discover_from_roots(vec![temp.path().to_path_buf()]);
        assert!(report.candidates.is_empty());
        assert!(!report.issues.is_empty());
    }
}
