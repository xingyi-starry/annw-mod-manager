# annw-mod-tool

```text
annw-mod-tool manifest validate <MANIFEST> [--kind mod|runtime]
annw-mod-tool manifest pack <PAYLOAD_DIR> <DRAFT> <ZIP> --manifest-out <MANIFEST>
annw-mod-tool archive verify <ARCHIVE> <MANIFEST> [--kind mod|runtime]
annw-mod-tool schema export --output-dir <DIR>
annw-mod-tool index build <MANIFEST_DIR> <OUTPUT> <API_HOST> [PREVIOUS] [--issued-at RFC3339]
annw-mod-tool index sign <INDEX> <SECRET_KEY> <SIGNATURE> [--minisign PATH]
annw-mod-tool index verify <INDEX> <SIGNATURE> <PUBLIC_KEY>
annw-mod-tool mirror sync <INDEX> <PUBLIC_KEY> <OUTPUT> [--signature PATH_OR_URL] [--artifact-host HOST]
```

All commands that process URLs accept `--allow-file-urls` and `--allow-local-http` for local fixtures. Neither flag weakens production HTTPS defaults silently. Local paths are used directly for manifest/archive operations; mirror inputs can be paths or HTTP(S)/file locations.

`manifest pack` includes only files explicitly listed in the draft, uses sorted entries and a fixed timestamp/permissions/deflate level, and fills only the outer artifact size/digest. Real payload file sizes/digests must already be correct. Top-level README, licenses, uninstall scripts and unregistered files are rejected rather than installed into the game.

`index sign` executes the user's minisign binary and never generates a maintainer private key. Verification and mirror sync use `annw-mod-core` cryptographic verification.
