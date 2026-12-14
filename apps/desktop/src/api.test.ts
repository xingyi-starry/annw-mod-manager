import { describe, expect, it, vi } from "vitest";
import { onOperationProgress, planInstall, type InstallPlan } from "./api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(vi.fn()),
}));

describe("runtime boundary", () => {
  it("sends a complete batch to Rust and refreshes local state through its read-only command", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const { planInstallMany, refreshLocalState } = await import("./api");
    window.__TAURI_INTERNALS__ = {};
    vi.mocked(invoke)
      .mockResolvedValueOnce({})
      .mockResolvedValueOnce({ installed: [] });
    const selections = [
      { modId: "a", version: "2.0.0" },
      { modId: "b", version: "2.0.0" },
    ];
    await planInstallMany(selections);
    expect(invoke).toHaveBeenLastCalledWith("plan_install_many", {
      selections,
    });
    await refreshLocalState();
    expect(invoke).toHaveBeenLastCalledWith("refresh_local_state", {});
  });

  it("uses browser fixtures only outside Tauri", async () => {
    const plan = await planInstall("annw-rebalanced", "1.5.0");
    expect(plan.version).toBe("1.5.0");
    expect(plan.conflicts).toHaveLength(1);
  });

  it("propagates real Tauri command failure instead of returning mock success", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    vi.mocked(invoke).mockRejectedValueOnce(
      "Package SHA-256 mismatch; transaction rolled back",
    );
    window.__TAURI_INTERNALS__ = {};
    await expect(planInstall("annw-rebalanced", "1.5.0")).rejects.toMatchObject(
      { code: "integrity-verification-failed" },
    );
    expect(invoke).toHaveBeenCalledWith("plan_install", {
      modId: "annw-rebalanced",
      version: "1.5.0",
    });
  });

  it("passes explicit conflict backup consent to Rust", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    vi.mocked(invoke).mockResolvedValueOnce({
      operationId: "real",
      status: "completed",
      message: "ok",
    });
    window.__TAURI_INTERNALS__ = {};
    const { installMod } = await import("./api");
    await installMod(
      {
        operationId: "real",
        modId: "test",
        version: "1.0.0",
        downloads: [],
        targetPaths: [],
        warnings: [],
        conflicts: [],
      } as InstallPlan,
      true,
    );
    expect(invoke).toHaveBeenLastCalledWith(
      "install_mod",
      expect.objectContaining({ backupConflicts: true }),
    );
  });

  it("preserves structured integrity failures and listens to the agreed Tauri event", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    vi.mocked(invoke).mockRejectedValueOnce({
      message: "Invalid registry signature",
      code: "signature-invalid",
    });
    window.__TAURI_INTERNALS__ = {};
    await expect(planInstall("annw-rebalanced", "1.5.0")).rejects.toMatchObject(
      { code: "signature-invalid", message: "Invalid registry signature" },
    );
    await onOperationProgress(vi.fn());
    const { listen } = await import("@tauri-apps/api/event");
    expect(listen).toHaveBeenCalledWith(
      "operation-progress",
      expect.any(Function),
    );
  });
});
