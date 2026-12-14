# ANNW Mod Manager desktop

React + TypeScript frontend and the minimal Tauri 2 Windows shell. The Vite development server uses port **1420** (`strictPort`).

```sh
pnpm dev          # explicit stateful mock data in a browser
pnpm test         # Vitest + Testing Library
pnpm build        # strict TypeScript check + production web bundle
pnpm tauri dev    # real Tauri runtime; no mock fallback
```

The mock runs only when `window.__TAURI_INTERNALS__` is absent. In Tauri, every command is invoked and errors reach the UI; no successful mock replacement is possible.

## Backend integration contract

`src/api.ts` is the frontend view of the serializable models and wrappers. Rust argument keys are `camelCase`. `src-tauri/src/` registers and implements the commands, backed by the shared Rust core and local transactional engine. Registry snapshots and pending plans are kept as trusted backend state; a WebView cannot replace package paths, URLs, hashes, or versions by editing a displayed plan.

- `discover_games`, `select_game_root`, `bootstrap`, `refresh_registry`
- `plan_install`, `install_mod`, `plan_uninstall`, `uninstall_mod`
- `verify_installation`, `update_settings`, `check_app_updates`, `clear_cache`

`install_mod` receives the complete validated plan plus `backupConflicts`; it must not silently overwrite different-hash or foreign files. All operations emit `operation-progress` with the `OperationProgress` shape, including `completed`, `failed`, and `rolled-back`. Signature and hash failures must use a recognizable error/code, not a generic network failure.

The backend always verifies mirror signatures and downloaded SHA-256 values. There is intentionally no switch to disable verification, no background mod upgrade/process watcher/hot profile switch, and no application auto-install updater. Production registry trust requires the minisign public key at build time; API Host and the independent application update-check toggle are desktop settings.
