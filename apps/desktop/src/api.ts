import type { Language } from "./i18n";

/** Shared frontend/backend contract. All Rust command arguments use camelCase. */
export type Health = "complete" | "modified" | "missing" | "conflict";
export type CompatibilityLevel = "compatible" | "warning" | "incompatible";
export type OperationKind = "install" | "update" | "uninstall" | "verify";

export interface GameCandidate {
  id: string;
  root: string;
  source: "steam" | "manual";
  version?: string;
}

export interface BepInExStatus {
  installed: boolean;
  managed: boolean;
  version?: string;
  architecture?: "x64";
  healthy: boolean;
  path?: string;
}

export interface GameContext {
  root: string;
  version: string;
  assemblySha256: string;
  bepInEx: BepInExStatus;
}

export interface RegistryStatus {
  state: "idle" | "loading" | "ready" | "error";
  source: string;
  refreshedAt?: string;
  error?: string;
}

export interface ModFile {
  path: string;
  sha256: string;
  size: number;
}

export interface ModDependency {
  id: string;
  name: string;
  version: string;
}

export interface ModVersion {
  version: string;
  channel: "stable" | "prerelease";
  size: number;
  sha256: string;
  publishedAt: string;
  files: ModFile[];
  dependencies: ModDependency[];
  conflicts: ModDependency[];
  gameVersions: string[];
  bepInExVersions: string[];
  assemblySha256s: string[];
}

export interface RemoteMod {
  id: string;
  name: string;
  summary: string;
  description: string;
  author: string;
  license: string;
  homepage: string;
  tags: string[];
  versions: ModVersion[];
}

export interface InstalledMod {
  id: string;
  name: string;
  version: string;
  health: Health;
  latestVersion?: string;
  path: string;
}

export interface Settings {
  apiHost: string;
  language: Language;
  checkAppUpdates: boolean;
  cacheBytes: number;
  cachePath: string;
}

export interface BootstrapData {
  candidates: GameCandidate[];
  game?: GameContext;
  registry: RegistryStatus;
  mods: RemoteMod[];
  runtimeVersions: string[];
  installed: InstalledMod[];
  settings: Settings;
}

export interface InstallSelection {
  modId: string;
  version: string;
}
export interface LocalState {
  game?: GameContext;
  installed: InstalledMod[];
}

export interface CompatibilityWarning {
  level: CompatibilityLevel;
  code:
    | "game-version"
    | "bepinex-version"
    | "assembly-mismatch"
    | "runtime-requirement"
    | "runtime-removed"
    | "dependency-conflict";
  message: string;
}

export interface PlanConflict {
  path: string;
  expectedSha256?: string;
  actualSha256?: string;
  reason: "different-hash" | "foreign-file";
}

export interface PlannedDownload {
  modId: string;
  name: string;
  version: string;
  url: string;
  sha256: string;
  size: number;
}

export interface InstallPlan {
  operationId: string;
  modId: string;
  version: string;
  downloads: PlannedDownload[];
  targetPaths: string[];
  warnings: CompatibilityWarning[];
  conflicts: PlanConflict[];
}

export interface UninstallPlan {
  operationId: string;
  modId: string;
  version: string;
  targetPaths: string[];
  warnings: CompatibilityWarning[];
}

export type OperationStatus =
  "running" | "completed" | "failed" | "rolled-back";
export interface OperationProgress {
  operationId: string;
  kind: OperationKind;
  status: OperationStatus;
  phase: string;
  completed: number;
  total: number;
  currentFile?: string;
  message?: string;
  errorCode?: string;
}

export interface OperationResult {
  operationId: string;
  status: "completed" | "failed" | "rolled-back";
  message: string;
  errorCode?: string;
}

export interface AppUpdate {
  available: boolean;
  version?: string;
  downloadUrl?: string;
  notes?: string;
}

export interface CacheResult {
  freedBytes: number;
}

export class BackendError extends Error {
  constructor(
    message: string,
    public readonly code = "backend-error",
  ) {
    super(message);
    this.name = "BackendError";
  }
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

export const isTauriRuntime = (): boolean =>
  Boolean(window.__TAURI_INTERNALS__);

async function invokeCommand<T>(
  command: string,
  args: Record<string, unknown> = {},
): Promise<T> {
  if (isTauriRuntime()) {
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      // Never turn a failed real operation into a successful mock operation.
      if (error instanceof BackendError) throw error;
      const structured =
        error && typeof error === "object"
          ? (error as { message?: unknown; code?: unknown })
          : undefined;
      const message =
        typeof error === "string"
          ? error
          : error instanceof Error
            ? error.message
            : typeof structured?.message === "string"
              ? structured.message
              : String(error);
      const code =
        typeof structured?.code === "string"
          ? structured.code
          : isSignatureError(message)
            ? "integrity-verification-failed"
            : "backend-error";
      throw new BackendError(message, code);
    }
  }
  return mockInvoke<T>(command, args);
}

function isSignatureError(message: string): boolean {
  return /signature|hash mismatch|sha-?256|签名|哈希/i.test(message);
}

export const discoverGames = () =>
  invokeCommand<GameCandidate[]>("discover_games");
export const selectGameRoot = (root: string) =>
  invokeCommand<BootstrapData>("select_game_root", { root });
export const chooseGameDirectory = () =>
  invokeCommand<string | null>("choose_game_directory");
export const bootstrap = () => invokeCommand<BootstrapData>("bootstrap");
export const refreshRegistry = () =>
  invokeCommand<{
    mods: RemoteMod[];
    registry: RegistryStatus;
    runtimeVersions: string[];
  }>("refresh_registry");
export const planInstall = (modId: string, version: string) =>
  invokeCommand<InstallPlan>("plan_install", { modId, version });
export const planRuntimeInstall = (version: string) =>
  invokeCommand<InstallPlan>("plan_runtime_install", { version });
export const planRuntimeUninstall = () =>
  invokeCommand<UninstallPlan>("plan_runtime_uninstall");
export const planInstallMany = (selections: InstallSelection[]) =>
  invokeCommand<InstallPlan>("plan_install_many", { selections });
export const refreshLocalState = () =>
  invokeCommand<LocalState>("refresh_local_state");
export const installMod = (plan: InstallPlan, backupConflicts: boolean) =>
  invokeCommand<OperationResult>("install_mod", { plan, backupConflicts });
export const planUninstall = (modId: string) =>
  invokeCommand<UninstallPlan>("plan_uninstall", { modId });
export const uninstallMod = (plan: UninstallPlan) =>
  invokeCommand<OperationResult>("uninstall_mod", { plan });
export const verifyInstallation = () =>
  invokeCommand<InstalledMod[]>("verify_installation");
export const updateSettings = (settings: Settings) =>
  invokeCommand<Settings>("update_settings", { settings });
export const checkAppUpdates = () =>
  invokeCommand<AppUpdate>("check_app_updates");
export const clearCache = () => invokeCommand<CacheResult>("clear_cache");

export type ProgressListener = (progress: OperationProgress) => void;
const mockProgressListeners = new Set<ProgressListener>();

/** Tauri emits a globally named event; mock mode uses the same event shape locally. */
export async function onOperationProgress(
  listener: ProgressListener,
): Promise<() => void> {
  if (isTauriRuntime()) {
    const { listen } = await import("@tauri-apps/api/event");
    return listen<OperationProgress>("operation-progress", (event) =>
      listener(event.payload),
    );
  }
  mockProgressListeners.add(listener);
  return () => mockProgressListeners.delete(listener);
}

function emitMockProgress(progress: OperationProgress): void {
  mockProgressListeners.forEach((listener) => listener(progress));
}

export function formatBytes(bytes: number, locale: Language = "en"): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  const index = Math.min(
    Math.floor(Math.log(bytes) / Math.log(1024)),
    units.length - 1,
  );
  return `${new Intl.NumberFormat(locale === "zh" ? "zh-CN" : "en-US", { maximumFractionDigits: 1 }).format(bytes / 1024 ** index)} ${units[index]}`;
}

// Explicit, stateful development fixture. It is never registered in a Tauri WebView.
const mockGame: GameContext = {
  root: "C:\\Program Files (x86)\\Steam\\steamapps\\common\\Tactical Annihilation",
  version: "1.0.12",
  assemblySha256:
    "B10F623D82BD1307C334D8AE9EBC5E24C7D8C94D1F4BFFF91BFBD25666D7DFBA",
  bepInEx: {
    installed: true,
    managed: true,
    version: "5.4.23.5",
    architecture: "x64",
    healthy: true,
    path: "BepInEx\\core\\BepInEx.dll",
  },
};

const files = (mod: string, version: string): ModFile[] => [
  {
    path: `BepInEx\\plugins\\${mod}\\${mod}.dll`,
    sha256:
      `${version.replaceAll(".", "")}a2d091398cff771fef0c2f8ee56da573a85bfcea9374302dc345290de91`.slice(
        0,
        64,
      ),
    size: 284672,
  },
  {
    path: `BepInEx\\plugins\\${mod}\\README.md`,
    sha256:
      "6f225241cb2dcd51159445d956b481e703519489d0a6ed7d9147812fe63abd675d69d80d95b8451b6ef8624024",
    size: 4280,
  },
];

const baseDependencies: ModDependency[] = [
  { id: "annw-core", name: "ANNW Core", version: "2.3.1" },
];
const mockMods: RemoteMod[] = [
  {
    id: "annw-rebalanced",
    name: "ANNW Rebalanced",
    summary: "A carefully tuned multiplayer sandbox with more viable units.",
    description:
      "Rebalances unit costs, armor and weapon ranges for coordinated multiplayer battles. Every change is documented and can be reviewed before installation.",
    author: "XingyiStarry",
    license: "MIT",
    homepage: "https://github.com/xingyistarry/annw-rebalanced",
    tags: ["balance", "multiplayer"],
    versions: [
      {
        version: "1.5.0",
        channel: "stable",
        size: 832512,
        sha256:
          "d271bb84a20c5f85b62acf29bd85dcf05e18a685a37dd7b31bcf7f092d7088f61caf9ff149237a607929f896382ef0",
        publishedAt: "2026-12-10",
        files: files("ANNWRebalanced", "1.5.0"),
        dependencies: [
          ...baseDependencies,
          { id: "annw-tools", name: "ANNW Tools", version: "1.2.0" },
        ],
        conflicts: [
          { id: "legacy-balance", name: "Legacy Balance Pack", version: "*" },
        ],
        gameVersions: ["1.0.12"],
        bepInExVersions: ["5.4.23.5"],
        assemblySha256s: [mockGame.assemblySha256.toLowerCase()],
      },
      {
        version: "1.4.2",
        channel: "stable",
        size: 712704,
        sha256:
          "90af199b2012460c2b92c7d5b0b32ab23bac1a42e35c878b8fe0d758ad94556bfc2276a009b8cac577984441fd01",
        publishedAt: "2026-11-05",
        files: files("ANNWRebalanced", "1.4.2"),
        dependencies: baseDependencies,
        conflicts: [],
        gameVersions: ["1.0.11"],
        bepInExVersions: ["5.4.22"],
        assemblySha256s: [
          "d7b6a144d6d12f4b565ef9b9c33fa3a082908dd250c6b07ae50f9e01402aff4fb25d6afda4",
        ],
      },
    ],
  },
  {
    id: "annw-core",
    name: "ANNW Core",
    summary: "Shared services and safe extension points for ANNW mods.",
    description:
      "The common foundation required by Rebalanced and other mods. Includes deterministic helpers and compatibility shims.",
    author: "XingyiStarry",
    license: "LGPL-3.0",
    homepage: "https://github.com/xingyistarry/annw-core",
    tags: ["library", "multiplayer"],
    versions: [
      {
        version: "2.3.1",
        channel: "stable",
        size: 420000,
        sha256:
          "0f98f112ee941af7895c6a4cf3e989aacaecfe97e9baff79cf3f905ace14bc0c6af0fc378739d3ad848cc0a106874280",
        publishedAt: "2026-12-02",
        files: files("ANNWCore", "2.3.1"),
        dependencies: [],
        conflicts: [],
        gameVersions: ["1.0.12"],
        bepInExVersions: ["5.4.23.5"],
        assemblySha256s: [mockGame.assemblySha256.toLowerCase()],
      },
    ],
  },
  {
    id: "skirmish-plus",
    name: "Skirmish+",
    summary: "Additional scenarios, teams and challenge rules.",
    description:
      "An independent collection of community-made battle scenarios. Does not alter your base game files.",
    author: "TA Community",
    license: "Apache-2.0",
    homepage: "https://example.com/skirmish-plus",
    tags: ["gameplay"],
    versions: [
      {
        version: "0.9.4",
        channel: "prerelease",
        size: 1258291,
        sha256:
          "712ac5e9e22553f4f8148744a07a75b7bacccba89c90a6b2a7aa76eeb66243a05e3ad2c562b1c9358b99393259382f",
        publishedAt: "2026-12-08",
        files: files("SkirmishPlus", "0.9.4"),
        dependencies: [],
        conflicts: [],
        gameVersions: ["1.0.12"],
        bepInExVersions: ["5.4.23.5"],
        assemblySha256s: [],
      },
    ],
  },
];
let mockInstalled: InstalledMod[] = [
  {
    id: "annw-core",
    name: "ANNW Core",
    version: "2.3.1",
    health: "complete",
    path: "BepInEx\\plugins\\ANNWCore",
  },
  {
    id: "community-hud",
    name: "Community HUD",
    version: "0.8.2",
    health: "modified",
    path: "BepInEx\\plugins\\CommunityHUD",
  },
];
let mockSettings: Settings = {
  apiHost: "",
  language: "en",
  checkAppUpdates: true,
  cacheBytes: 48_234_496,
  cachePath: "%LOCALAPPDATA%\\com.xingyistarry.annwmodmanager\\cache",
};

function makeBootstrap(): BootstrapData {
  return {
    candidates: [
      {
        id: "steam-main",
        root: mockGame.root,
        source: "steam",
        version: mockGame.version,
      },
    ],
    game: mockGame,
    registry: {
      state: "ready",
      source: "GitHub",
      refreshedAt: "2026-12-14T06:00:00Z",
    },
    mods: mockMods,
    runtimeVersions: ["5.4.23.5"],
    installed: mockInstalled,
    settings: mockSettings,
  };
}

function createInstallPlan(modId: string, version: string): InstallPlan {
  const mod = mockMods.find((item) => item.id === modId);
  const selected = mod?.versions.find((item) => item.version === version);
  if (!mod || !selected)
    throw new BackendError(
      "The selected mod version no longer exists.",
      "version-not-found",
    );
  const warnings: CompatibilityWarning[] = [];
  if (!selected.gameVersions.includes(mockGame.version))
    warnings.push({
      level: "incompatible",
      code: "game-version",
      message: `Requires game ${selected.gameVersions.join(", ")}; installed game is ${mockGame.version}.`,
    });
  if (
    mockGame.bepInEx.version &&
    !selected.bepInExVersions.includes(mockGame.bepInEx.version)
  )
    warnings.push({
      level: "warning",
      code: "bepinex-version",
      message: `Tested with BepInEx ${selected.bepInExVersions.join(", ")}; installed runtime is ${mockGame.bepInEx.version}.`,
    });
  if (
    selected.assemblySha256s.length &&
    !selected.assemblySha256s.some(
      (sha) => sha.toLowerCase() === mockGame.assemblySha256.toLowerCase(),
    )
  )
    warnings.push({
      level: "incompatible",
      code: "assembly-mismatch",
      message: "The mod was not built for this Assembly-CSharp.dll SHA-256.",
    });
  const downloads: PlannedDownload[] = [
    {
      modId,
      name: mod.name,
      version,
      url: `https://github.com/xingyistarry/${modId}/releases/download/v${version}/${modId}-${version}.zip`,
      sha256: selected.sha256,
      size: selected.size,
    },
  ];
  selected.dependencies
    .filter(
      (dependency) =>
        dependency.id !== modId &&
        !mockInstalled.some(
          (item) =>
            item.id === dependency.id && item.version === dependency.version,
        ),
    )
    .forEach((dependency) =>
      downloads.push({
        modId: dependency.id,
        name: dependency.name,
        version: dependency.version,
        url: `https://github.com/xingyistarry/${dependency.id}/releases/download/v${dependency.version}/${dependency.id}-${dependency.version}.zip`,
        sha256: "bb".repeat(32),
        size: 482344,
      }),
    );
  return {
    operationId: `mock-install-${Date.now()}`,
    modId,
    version,
    downloads,
    targetPaths: selected.files.map((file) => `${mockGame.root}\\${file.path}`),
    warnings,
    conflicts:
      modId === "annw-rebalanced"
        ? [
            {
              path: `${mockGame.root}\\BepInEx\\plugins\\ANNWRebalanced\\ANNWRebalanced.dll`,
              expectedSha256: selected.files[0].sha256,
              actualSha256: "ab".repeat(32),
              reason: "different-hash",
            },
          ]
        : [],
  };
}

async function mockInvoke<T>(
  command: string,
  args: Record<string, unknown>,
): Promise<T> {
  await Promise.resolve();
  switch (command) {
    case "refresh_local_state":
      return {
        game: structuredClone(mockGame),
        installed: structuredClone(mockInstalled),
      } as T;
    case "plan_install_many": {
      const selections = args.selections as InstallSelection[];
      if (!selections.length)
        throw new BackendError("Empty selection.", "invalid-selection");
      const plans = selections.map((selection) =>
        createInstallPlan(selection.modId, selection.version),
      );
      const downloads = new Map(
        plans
          .flatMap((plan) => plan.downloads)
          .map((download) => [download.modId, download]),
      );
      return {
        ...plans[0],
        operationId: `mock-batch-${Date.now()}`,
        downloads: [...downloads.values()],
        targetPaths: [...new Set(plans.flatMap((plan) => plan.targetPaths))],
        warnings: plans.flatMap((plan) => plan.warnings),
        conflicts: plans.flatMap((plan) => plan.conflicts),
      } as T;
    }
    case "choose_game_directory":
      return null as T;
    case "bootstrap":
      return makeBootstrap() as T;
    case "select_game_root":
      mockGame.root = String(args.root);
      return makeBootstrap() as T;
    case "discover_games":
      return makeBootstrap().candidates as T;
    case "refresh_registry":
      return {
        mods: mockMods,
        runtimeVersions: ["5.4.23.5"],
        registry: {
          ...makeBootstrap().registry,
          refreshedAt: new Date().toISOString(),
        },
      } as T;
    case "plan_runtime_install": {
      const version = String(args.version);
      if (!makeBootstrap().runtimeVersions.includes(version))
        throw new BackendError(
          "Runtime version not found.",
          "version-not-found",
        );
      return {
        operationId: `mock-runtime-install-${Date.now()}`,
        modId: "bepinex",
        version,
        downloads: [
          {
            modId: "bepinex",
            name: "BepInEx",
            version,
            url: "https://example.invalid/bepinex.zip",
            sha256: "ab".repeat(32),
            size: 1000,
          },
        ],
        targetPaths: [
          "winhttp.dll",
          "doorstop_config.ini",
          ".doorstop_version",
          "BepInEx/core/BepInEx.dll",
        ].map((path) => `${mockGame.root}\\${path}`),
        warnings: [],
        conflicts: [],
      } as T;
    }
    case "plan_runtime_uninstall":
      if (!mockGame.bepInEx.managed)
        throw new BackendError("Runtime is not managed.", "not-installed");
      return {
        operationId: `mock-runtime-uninstall-${Date.now()}`,
        modId: "bepinex",
        version: mockGame.bepInEx.version,
        targetPaths: [
          `${mockGame.root}\\winhttp.dll`,
          `${mockGame.root}\\BepInEx\\core\\BepInEx.dll`,
        ],
        warnings: [{ level: "warning", code: "runtime-removed", message: "" }],
      } as T;
    case "plan_install":
      return createInstallPlan(String(args.modId), String(args.version)) as T;
    case "plan_uninstall": {
      const installed = mockInstalled.find((item) => item.id === args.modId);
      if (!installed)
        throw new BackendError("Mod is not installed.", "not-installed");
      return {
        operationId: `mock-uninstall-${Date.now()}`,
        modId: installed.id,
        version: installed.version,
        targetPaths: [`${mockGame.root}\\${installed.path}`],
        warnings: [],
      } as T;
    }
    case "install_mod": {
      const plan = args.plan as InstallPlan;
      if (!args.backupConflicts && plan.conflicts.length > 0)
        throw new BackendError(
          "Conflicting files were not overwritten. Select backup and overwrite to continue.",
          "conflict-not-acknowledged",
        );
      emitMockProgress({
        operationId: plan.operationId,
        kind: "install",
        status: "running",
        phase: "download",
        completed: 1,
        total: 2,
        message: "Verifying package signatures and hashes…",
      });
      if (plan.modId === "bepinex") {
        mockGame.bepInEx = {
          installed: true,
          managed: true,
          healthy: true,
          version: plan.version,
          architecture: "x64",
          path: "BepInEx/core/BepInEx.dll",
        };
        emitMockProgress({
          operationId: plan.operationId,
          kind: "install",
          status: "completed",
          phase: "finished",
          completed: 2,
          total: 2,
        });
        return {
          operationId: plan.operationId,
          status: "completed",
          message: "Runtime installed.",
        } as T;
      }
      for (const download of plan.downloads) {
        const mod = mockMods.find((item) => item.id === download.modId);
        if (!mod) continue;
        mockInstalled = [
          ...mockInstalled.filter((item) => item.id !== mod.id),
          {
            id: mod.id,
            name: mod.name,
            version: download.version,
            health: "complete",
            path: `BepInEx\\plugins\\${mod.id}`,
          },
        ];
      }
      emitMockProgress({
        operationId: plan.operationId,
        kind: "install",
        status: "completed",
        phase: "finished",
        completed: 2,
        total: 2,
        message: "Transaction committed.",
      });
      return {
        operationId: plan.operationId,
        status: "completed",
        message: "Installed successfully.",
      } as T;
    }
    case "uninstall_mod": {
      const plan = args.plan as UninstallPlan;
      emitMockProgress({
        operationId: plan.operationId,
        kind: "uninstall",
        status: "running",
        phase: "backup",
        completed: 0,
        total: 1,
      });
      if (plan.modId === "bepinex") {
        mockGame.bepInEx = { installed: false, managed: false, healthy: false };
      }
      mockInstalled = mockInstalled.filter((item) => item.id !== plan.modId);
      emitMockProgress({
        operationId: plan.operationId,
        kind: "uninstall",
        status: "completed",
        phase: "finished",
        completed: 1,
        total: 1,
      });
      return {
        operationId: plan.operationId,
        status: "completed",
        message: "Uninstalled successfully.",
      } as T;
    }
    case "verify_installation":
      return mockInstalled.map((item) => ({
        ...item,
        health: item.id === "community-hud" ? "modified" : "complete",
      })) as T;
    case "update_settings":
      mockSettings = args.settings as Settings;
      return mockSettings as T;
    case "check_app_updates":
      return {
        available: true,
        version: "0.2.0",
        downloadUrl:
          "https://github.com/xingyistarry/annw-mod-manager/releases/latest",
        notes:
          "Manual download only. This manager never installs updates automatically.",
      } as T;
    case "clear_cache":
      mockSettings = { ...mockSettings, cacheBytes: 0 };
      return { freedBytes: 48_234_496 } as T;
    default:
      throw new BackendError(
        `Unsupported mock command: ${command}`,
        "unknown-command",
      );
  }
}
