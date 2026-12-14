import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "./api";
import App from "./App";
import { I18nProvider } from "./i18n";

beforeEach(() => {
  // Most interaction tests isolate local operations from the background request.
  vi.spyOn(api, "refreshRegistry").mockImplementation(
    () => new Promise(() => {}),
  );
});
afterEach(() => vi.restoreAllMocks());

function renderApp() {
  return render(
    <I18nProvider>
      <App />
    </I18nProvider>,
  );
}

describe("desktop key interactions", () => {
  it("renders cached pages while launch refresh is pending, then applies metadata without resetting navigation", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    let finish!: (
      result: Awaited<ReturnType<typeof api.refreshRegistry>>,
    ) => void;
    vi.mocked(api.refreshRegistry).mockImplementation(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(screen.getByRole("button", { name: /Installed/ }));
    expect(
      await screen.findByRole("heading", { name: "Installed", level: 1 }),
    ).toBeInTheDocument();
    expect(screen.getByText(initial.installed[0].name)).toBeInTheDocument();
    finish({
      mods: initial.mods,
      runtimeVersions: initial.runtimeVersions,
      registry: { ...initial.registry, source: "refreshed" },
    });
    await waitFor(() =>
      expect(
        screen.getByRole("heading", { name: "Installed", level: 1 }),
      ).toBeInTheDocument(),
    );
  });

  it("autosaves mirror input on completion and uses the folder button to select a directory", async () => {
    const user = userEvent.setup();
    const save = vi.spyOn(api, "updateSettings");
    const picker = vi
      .spyOn(api, "chooseGameDirectory")
      .mockResolvedValue("D:\\PickedGame");
    const select = vi.spyOn(api, "selectGameRoot");
    renderApp();
    await user.click(await screen.findByRole("button", { name: "Settings" }));
    const mirror = screen.getByRole("textbox", {
      name: "Mirror configuration",
    });
    expect(mirror).toHaveValue("");
    await user.type(mirror, "https://mirror.example.test");
    expect(save).not.toHaveBeenCalled();
    await user.tab();
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        expect.objectContaining({ apiHost: "https://mirror.example.test" }),
      ),
    );
    const button = screen.getByRole("button", { name: "Choose directory" });
    expect(button.textContent).toBe("");
    await user.click(button);
    expect(picker).toHaveBeenCalledOnce();
    await waitFor(() => expect(select).toHaveBeenCalledWith("D:\\PickedGame"));
    expect(screen.queryByText("Settings saved.")).not.toBeInTheDocument();
  });

  it("installs from the browse card without opening details or a confirmation, and refreshes only local state", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const launch = vi.spyOn(api, "bootstrap");
    const install = vi.spyOn(api, "installMod").mockResolvedValue({
      operationId: "direct",
      status: "completed",
      message: "ok",
    });
    const local = vi.spyOn(api, "refreshLocalState").mockResolvedValue({
      game: initial.game,
      installed: [
        ...initial.installed,
        {
          id: "skirmish-plus",
          name: "Skirmish+",
          version: "0.9.4",
          health: "complete",
          path: "BepInEx/plugins/skirmish-plus",
        },
      ],
    });
    renderApp();
    await user.click(
      await screen.findByRole("button", { name: "Install Skirmish+" }),
    );
    await screen.findByText("Skirmish+ 0.9.4 installed successfully.");
    expect(install).toHaveBeenCalledOnce();
    expect(install).toHaveBeenCalledWith(
      expect.objectContaining({ modId: "skirmish-plus" }),
      false,
    );
    expect(local).toHaveBeenCalledOnce();
    expect(launch).toHaveBeenCalledOnce();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByText("All mods")).not.toBeInTheDocument();
    expect(
      screen.getByRole("heading", { name: "Browse mods", level: 1 }),
    ).toBeInTheDocument();
  });

  it("submits a mixed install/update selection together and confirms only conflicting files", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const conflict = await api.planInstall("annw-rebalanced", "1.5.0");
    vi.spyOn(api, "bootstrap").mockResolvedValueOnce({
      ...initial,
      installed: [
        ...initial.installed,
        {
          id: "annw-rebalanced",
          name: "ANNW Rebalanced",
          version: "1.4.2",
          latestVersion: "1.5.0",
          health: "complete",
          path: "BepInEx/plugins/ANNWRebalanced",
        },
      ],
    });
    const batch = vi.spyOn(api, "planInstallMany").mockResolvedValue(conflict);
    const install = vi.spyOn(api, "installMod").mockResolvedValue({
      operationId: conflict.operationId,
      status: "completed",
      message: "ok",
    });
    vi.spyOn(api, "refreshLocalState").mockResolvedValue({
      game: initial.game,
      installed: initial.installed,
    });
    renderApp();
    await screen.findByRole("button", { name: "Update ANNW Rebalanced" });
    await user.click(
      screen.getByRole("checkbox", { name: "Select ANNW Rebalanced" }),
    );
    await user.click(
      screen.getByRole("checkbox", { name: "Select Skirmish+" }),
    );
    await user.click(
      screen.getByRole("button", { name: "Install / update selected" }),
    );
    await screen.findByRole("dialog", { name: "Existing files differ" });
    expect(batch).toHaveBeenCalledWith([
      { modId: "annw-rebalanced", version: "1.5.0" },
      { modId: "skirmish-plus", version: "0.9.4" },
    ]);
    expect(install).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(install).not.toHaveBeenCalled();
    await user.click(
      screen.getByRole("button", { name: "Install / update selected" }),
    );
    await screen.findByRole("dialog", { name: "Existing files differ" });
    await user.click(
      screen.getByRole("button", {
        name: "Back up conflicting files, then overwrite",
      }),
    );
    await screen.findByText("Installed / updated 2 mods.");
    expect(install).toHaveBeenCalledExactlyOnceWith(conflict, true);
  });

  it("installs a batch with compatibility warnings directly when there are no file conflicts", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const plan = await api.planInstall("annw-rebalanced", "1.4.2");
    const batch = vi
      .spyOn(api, "planInstallMany")
      .mockResolvedValue({ ...plan, conflicts: [] });
    const install = vi.spyOn(api, "installMod").mockResolvedValue({
      operationId: plan.operationId,
      status: "completed",
      message: "ok",
    });
    vi.spyOn(api, "refreshLocalState").mockResolvedValue({
      game: initial.game,
      installed: initial.installed,
    });
    renderApp();
    await user.click(
      await screen.findByRole("checkbox", { name: "Select all" }),
    );
    await user.click(
      screen.getByRole("button", { name: "Install / update selected" }),
    );
    await screen.findByText("Installed / updated 2 mods.");
    expect(batch).toHaveBeenCalledOnce();
    expect(install).toHaveBeenCalledWith(
      expect.objectContaining({ conflicts: [] }),
      false,
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByText(/Requires game 1.0.11/)).toBeInTheDocument();
  });

  it("updates directly from the installed page without a source badge or an install-plan dialog", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const plan = await api.planInstall("annw-core", "2.3.1");
    vi.spyOn(api, "bootstrap").mockResolvedValueOnce({
      ...initial,
      installed: initial.installed.map((mod) =>
        mod.id === "annw-core"
          ? { ...mod, version: "2.2.0", latestVersion: "2.3.1" }
          : mod,
      ),
    });
    const prepare = vi.spyOn(api, "planInstall").mockResolvedValue(plan);
    const install = vi.spyOn(api, "installMod").mockResolvedValue({
      operationId: plan.operationId,
      status: "completed",
      message: "ok",
    });
    vi.spyOn(api, "refreshLocalState").mockResolvedValue({
      game: initial.game,
      installed: initial.installed,
    });
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(
      screen.getByRole("button", { name: /^Installed(?: \d+)?$/ }),
    );
    expect(screen.queryByText("Managed")).not.toBeInTheDocument();
    expect(screen.queryByText("Adopted")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Update ANNW Core" }));
    await screen.findByText("ANNW Core updated to 2.3.1.");
    expect(prepare).toHaveBeenCalledWith("annw-core", "2.3.1");
    expect(install).toHaveBeenCalledWith(plan, false);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Update ANNW Core" }),
    ).toBeDisabled();
  });

  it("does not report a rollback as a successful one-click installation and leaves the button available to retry", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "installMod").mockResolvedValue({
      operationId: "failed",
      status: "rolled-back",
      message: "Files restored after deployment failure",
    });
    const local = vi.spyOn(api, "refreshLocalState");
    renderApp();
    await user.click(
      await screen.findByRole("button", { name: "Install Skirmish+" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Files restored after deployment failure",
    );
    expect(local).not.toHaveBeenCalled();
    expect(
      screen.queryByText(/installed successfully/),
    ).not.toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Install Skirmish+" }),
    ).toBeEnabled();
  });

  it("keeps the installed page usable without verified runtime metadata and does not offer to remove unknown files", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const spy = vi.spyOn(api, "bootstrap").mockResolvedValueOnce({
      ...initial,
      runtimeVersions: [],
      game: {
        ...initial.game!,
        bepInEx: { installed: true, managed: false, healthy: false },
      },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(
      screen.getByRole("button", { name: /^Installed(?: \d+)?$/ }),
    );
    expect(
      screen.getByText("Runtime incomplete or modified"),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Install / repair BepInEx" }),
    ).toBeDisabled();
    expect(
      screen.getByRole("button", { name: "Uninstall BepInEx" }),
    ).toBeDisabled();
    expect(
      screen.getByText("Refresh metadata to load available BepInEx versions."),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(
      screen.getByRole("textbox", { name: "Game directory" }),
    ).toBeEnabled();
    expect(
      screen.queryByRole("heading", { name: "BepInEx runtime" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Uninstall BepInEx" }),
    ).not.toBeInTheDocument();
    spy.mockRestore();
  });

  it("loads a game without BepInEx and installs it without a confirmation", async () => {
    const user = userEvent.setup();
    const initial = await api.bootstrap();
    const spy = vi.spyOn(api, "bootstrap").mockResolvedValueOnce({
      ...initial,
      game: {
        ...initial.game!,
        bepInEx: { installed: false, managed: false, healthy: false },
      },
    });
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(
      screen.getByRole("button", { name: /^Installed(?: \d+)?$/ }),
    );
    expect(screen.getByText("Runtime not found")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Uninstall BepInEx" }),
    ).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Install BepInEx" }));
    await screen.findByText("Runtime ready");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    spy.mockRestore();
  });

  it("uninstalls BepInEx separately, preserves mods, and offers installation afterwards", async () => {
    const user = userEvent.setup();
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    const before = (await api.bootstrap()).installed.map((mod) => mod.id);
    await user.click(
      screen.getByRole("button", { name: /^Installed(?: \d+)?$/ }),
    );
    await user.click(screen.getByRole("button", { name: "Uninstall BepInEx" }));
    await screen.findByRole("dialog", { name: "Confirm uninstall" });
    await user.click(screen.getByRole("button", { name: "Confirm uninstall" }));
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(screen.getByText("Runtime not found")).toBeInTheDocument();
    expect((await api.bootstrap()).installed.map((mod) => mod.id)).toEqual(
      before,
    );
    await user.click(screen.getByRole("button", { name: "Install BepInEx" }));
    await screen.findByText("Runtime ready");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("switches language without reloading game state", async () => {
    const user = userEvent.setup();
    const { container } = renderApp();
    expect(
      await screen.findByRole("heading", { name: "Browse mods", level: 1 }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(container.querySelector(".language-switch")).not.toBeInTheDocument();
    expect(container.querySelector(".topbar")).not.toBeInTheDocument();
    expect(screen.queryByText("Desktop")).not.toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: /简体中文/ }));
    expect(
      await screen.findByRole("heading", { name: "设置", level: 1 }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "浏览 Mod" }));
    expect(screen.getByRole("button", { name: "刷新" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "设置" }));
    await user.click(screen.getByRole("radio", { name: /English/ }));
    expect(
      await screen.findByRole("heading", { name: "Settings", level: 1 }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Browse mods" }));
    expect(
      screen.getByRole("heading", { name: "Browse mods", level: 1 }),
    ).toBeInTheDocument();
  });

  it("filters remote registry cards by search and tags", async () => {
    const user = userEvent.setup();
    renderApp();
    const search = await screen.findByRole("searchbox", {
      name: "Search mods",
    });
    await user.type(search, "Skirmish");
    expect(screen.getByText("Skirmish+")).toBeInTheDocument();
    expect(screen.queryByText("ANNW Core")).not.toBeInTheDocument();
    await user.clear(search);
    await user.type(search, "no-such-package");
    expect(
      screen.getByRole("heading", { name: "No mods found" }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(screen.getByText("ANNW Core")).toBeInTheDocument();
  });

  it("selects an older release and only confirms file conflicts without a compatibility gate", async () => {
    const user = userEvent.setup();
    renderApp();
    await user.click(
      await screen.findByRole("button", { name: "Details: ANNW Rebalanced" }),
    );
    const selector = screen.getByRole("combobox", { name: "Select a version" });
    await user.selectOptions(selector, "1.4.2");
    expect(selector).toHaveValue("1.4.2");
    expect(screen.getByText(/SHA-256 differs/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Install 1.4.2" }));
    expect(
      await screen.findByRole("dialog", { name: "Existing files differ" }),
    ).toBeInTheDocument();
    const confirm = screen.getByRole("button", {
      name: "Back up conflicting files, then overwrite",
    });
    expect(confirm).toBeEnabled();
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    await user.click(confirm);
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    expect(screen.getByText(/installed successfully/)).toBeInTheDocument();
  });

  it("keeps settings concise and persists the app update preference", async () => {
    const user = userEvent.setup();
    const { container } = renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const toggle = screen.getByRole("switch", { name: "Automatically check for updates" });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(
      screen.queryByRole("button", { name: "Save settings" }),
    ).not.toBeInTheDocument();
    expect(container.querySelector(".page-heading p")).not.toBeInTheDocument();
    expect(
      container.querySelector(".settings-section-heading p"),
    ).not.toBeInTheDocument();
    expect(container.querySelector(".security-note")).not.toBeInTheDocument();
    expect(screen.queryByText("Safety first")).not.toBeInTheDocument();
    expect(container.querySelector(".shield-status")).not.toBeInTheDocument();
  });

  it("changes the game root from settings", async () => {
    const user = userEvent.setup();
    renderApp();
    await screen.findByRole("heading", { name: "Browse mods", level: 1 });
    await user.click(screen.getByRole("button", { name: "Settings" }));
    const input = screen.getByRole("textbox", { name: "Game directory" });
    await user.clear(input);
    await user.type(input, "D:\\Games\\Tactical Annihilation");
    await user.tab();
    expect(input).toHaveValue("D:\\Games\\Tactical Annihilation");
    await user.click(screen.getByRole("button", { name: "Browse mods" }));
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(screen.getByRole("textbox", { name: "Game directory" })).toHaveValue(
      "D:\\Games\\Tactical Annihilation",
    );
  });
});
