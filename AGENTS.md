# ANNW Mod Manager maintenance constraints

- Keep registry schema, CLI validation, and client verification on the independent annw-mod-schema Rust core; CLI and author/maintainer Skills live in annw-mod-meta. Do not duplicate safety rules in TypeScript.
- Ordinary mods may write only within the approved BepInEx payload directories. BepInEx core and Doorstop belong exclusively to the runtime component; game files and root-level uninstall scripts are not mod payloads.
- Assembly-CSharp SHA-256 is the game compatibility authority. Display versions are advisory. Runtime/game incompatibility is a visible warning, not an installation block.
- The manager starts metadata refreshes at launch and on manual request only. Mod downloads and upgrades are user initiated. There is no game-process check, profile hot switching, or lockfile sharing in the first version.
- Never disable registry signature or content-hash verification in a production setting. Test keys must be unmistakably test-only; do not generate or commit maintainer private keys.
- Mirrors serve selected, already approved bytes by digest. Do not implement a general GitHub reverse proxy or turn API Host into a new trust root.
- Deployment is transactional and makes backups before replacing or deleting receipt-owned files. Strict automatic adoption writes only manager state. Unknown files in shared directories are never cleaned up as a mod's own files.
- Tests use synthetic archives and temporary game roots. Do not use the real development game installation as a test fixture and do not commit downloaded packages, local state, or generated installer artifacts.
- Keep the project on `stable-x86_64-pc-windows-msvc` as declared in `rust-toolchain.toml`. Tauri requires the corresponding Visual Studio C++ Build Tools; do not work around Windows GNU loader failures by replacing or injecting system DLLs.
- User-visible desktop strings belong in the Chinese and English resources. Keep availability, signature/hash failure, modified, missing, and conflict states distinguishable.
