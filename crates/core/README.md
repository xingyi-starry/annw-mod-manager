# annw-mod-core

Shared schema-v1 implementation for registry publishers, the CLI and desktop/local clients.

## Main API

- `ModManifest` / `RuntimeManifest`: strict Serde models; call `validate_with_options` after deserialization. Production validation accepts HTTPS only. `ValidationOptions` has explicit file and loopback-HTTP exceptions for tests.

Mod and dependency versions use SemVer. Runtime versions use `RuntimeVersion` / `RuntimeVersionRange` because official BepInEx releases include significant four-component versions such as `5.4.23.5`; these are not lossy SemVer mappings.
- `verify_zip_archive`: verifies the whole archive SHA-256/size, exact registered entry set, every file SHA-256/size and archive limits.
- `verify_zip_archive_to_temp[_with_ignored]`: returns `VerifiedTempArchive`, staged by `install_path` in an auto-deleted temporary directory. The ignored-entry variant is only for official BepInEx runtime `changelog.txt`; ignored files are never extracted.
- `resolve_install_plan`: deterministic backtracking over trusted/fetched manifests. Optional dependencies are not selected implicitly, but constrain a target selected by another path or through `ResolverContext::with_installed`. Installed manifests stay fixed and are marked `already_installed` for the deployment layer to filter. Missing dependencies, conflicts and cycles use stable `ErrorKind` values.
- `verify_minisign` / `MinisignPublicKey`: pure-Rust verification of legacy Ed25519 and minisign ED (`Ed25519(Blake2b-512(message))`) signatures, including trusted/global comment verification.
- `RegistryClient`: rustls blocking HTTP client for `/v1/index.json` and `/v1/index.json.minisig`, signed-index verification, hash-pinned manifests, ETag requests and generation rollback prevention.
- `artifact_candidate_urls`: optional custom mirror `/v1/artifacts/sha256/<hash>` first, then original URLs. `artifact_cache_path` provides the corresponding content-addressed cache layout.
- `mod_manifest_schema`, `runtime_manifest_schema`, `index_schema`: Schemars documents used by `annw-mod-tool schema export --output-dir`.

Only the deployment layer may move staged files into a game root. Compatibility is not interpreted here: game/assembly mismatch remains a visible warning decision for that layer.
