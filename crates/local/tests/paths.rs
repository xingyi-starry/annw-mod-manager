use annw_mod_local::paths::{normalize_relative_path, safe_target};
use annw_mod_local::PackageKind;

#[test]
fn rejects_path_escape_reserved_names_and_mod_runtime_cross_writes() {
    for path in [
        "../outside",
        "BepInEx/../AnnW.exe",
        "/absolute",
        "C:/absolute",
        "BepInEx\\plugins\\bad.dll",
        "BepInEx/plugins/CON.dll",
        "BepInEx/plugins/trailing. /file.dll",
        "BepInEx/core/injected.dll",
        "winhttp.dll",
    ] {
        assert!(
            normalize_relative_path(path).is_err() || {
                let temp = tempfile::tempdir().unwrap();
                safe_target(temp.path(), path, PackageKind::Mod).is_err()
            },
            "accepted {path}"
        );
    }
    let temp = tempfile::tempdir().unwrap();
    assert!(safe_target(temp.path(), "BepInEx/plugins/valid.dll", PackageKind::Mod).is_ok());
    assert!(safe_target(temp.path(), "BepInEx/core/injected.dll", PackageKind::Mod).is_err());
    assert!(safe_target(temp.path(), "winhttp.dll", PackageKind::Runtime).is_ok());
    assert!(safe_target(
        temp.path(),
        "BepInEx/plugins/injected.dll",
        PackageKind::Runtime
    )
    .is_err());
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_game_directory_and_ancestor() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join("game");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(game.join("BepInEx")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    symlink(&outside, game.join("BepInEx/plugins")).unwrap();
    let error = safe_target(&game, "BepInEx/plugins/escape.dll", PackageKind::Mod).unwrap_err();
    assert!(error.to_string().contains("symbolic link"));
}

#[cfg(windows)]
#[test]
fn refuses_windows_junction_when_available() {
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join("game");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(game.join("BepInEx")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let link = game.join("BepInEx/plugins");
    let status = std::process::Command::new("pwsh")
        .args([
            "-NoProfile",
            "-Command",
            "New-Item -ItemType Junction -Path $env:ANNW_JUNCTION_LINK -Target $env:ANNW_JUNCTION_TARGET -ErrorAction Stop | Out-Null",
        ])
        .env("ANNW_JUNCTION_LINK", &link)
        .env("ANNW_JUNCTION_TARGET", &outside)
        .status()
        .unwrap();
    assert!(
        status.success(),
        "directory junction creation should not require admin"
    );
    assert!(safe_target(&game, "BepInEx/plugins/escape.dll", PackageKind::Mod).is_err());
}
