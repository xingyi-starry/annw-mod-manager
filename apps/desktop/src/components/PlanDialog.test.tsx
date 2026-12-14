import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { BackendError, type InstallPlan } from "../api";
import { I18nProvider } from "../i18n";
import { PlanDialog } from "./PlanDialog";

const plan: InstallPlan = {
  operationId: "test",
  modId: "signed-mod",
  version: "1.0.0",
  downloads: [
    {
      modId: "signed-mod",
      name: "Signed Mod",
      version: "1.0.0",
      url: "https://example.com/mod.zip",
      sha256: "aa".repeat(32),
      size: 1024,
    },
  ],
  targetPaths: ["C:\\Game\\BepInEx\\plugins\\SignedMod"],
  warnings: [],
  conflicts: [],
};

describe("transaction failures", () => {
  it("distinguishes mirror signature and hash failures from network failures", async () => {
    const user = userEvent.setup();
    const execute = vi
      .fn()
      .mockRejectedValue(
        new BackendError(
          "Mirror signature is invalid for mod.zip",
          "integrity-verification-failed",
        ),
      );
    render(
      <I18nProvider>
        <PlanDialog
          request={{ kind: "install", plan }}
          onExecute={execute}
          onDone={vi.fn()}
          onCancel={vi.fn()}
        />
      </I18nProvider>,
    );
    await user.click(
      screen.getByRole("button", { name: "Confirm installation" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Integrity verification failed",
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "This is not a network failure",
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Mirror signature is invalid",
    );
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("never reports a returned rollback result as a successful transaction", async () => {
    const user = userEvent.setup();
    const onDone = vi.fn();
    const execute = vi
      .fn()
      .mockResolvedValue({
        operationId: "failed",
        status: "rolled-back",
        message: "Files restored after deployment failure",
      });
    render(
      <I18nProvider>
        <PlanDialog
          request={{ kind: "install", plan }}
          onExecute={execute}
          onDone={onDone}
          onCancel={vi.fn()}
        />
      </I18nProvider>,
    );
    await user.click(
      screen.getByRole("button", { name: "Confirm installation" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Files restored after deployment failure",
    );
    expect(onDone).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});
