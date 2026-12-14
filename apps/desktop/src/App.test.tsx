import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import App from "./App";
import { I18nProvider } from "./i18n";

function renderApp() {
  return render(
    <I18nProvider>
      <App />
    </I18nProvider>,
  );
}

describe("desktop key interactions", () => {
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
    await user.click(screen.getByRole("button", { name: "Save settings" }));
    expect(
      await screen.findByRole("heading", { name: "设置", level: 1 }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "浏览 Mod" }));
    expect(
      screen.getByRole("button", { name: "刷新元数据" }),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "设置" }));
    await user.click(screen.getByRole("radio", { name: /English/ }));
    await user.click(screen.getByRole("button", { name: "保存设置" }));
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

  it("selects an older release and permits acknowledged incompatibility, never silent overwrite", async () => {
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
      await screen.findByRole("dialog", { name: "Review installation" }),
    ).toBeInTheDocument();
    const confirm = screen.getByRole("button", {
      name: "Confirm installation",
    });
    expect(confirm).toBeDisabled();
    await user.click(
      screen.getByRole("checkbox", { name: /Back up conflicting files/ }),
    );
    expect(confirm).toBeDisabled();
    await user.click(
      screen.getByRole("checkbox", { name: /Compatibility acknowledgement/ }),
    );
    expect(confirm).toBeEnabled();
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
    const toggle = screen.getByRole("switch", { name: "Application updates" });
    expect(toggle).toHaveAttribute("aria-checked", "true");
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-checked", "false");
    await user.click(screen.getByRole("button", { name: "Save settings" }));
    expect(await screen.findByText("Settings saved.")).toBeInTheDocument();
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
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(input).toHaveValue("D:\\Games\\Tactical Annihilation");
    await user.click(screen.getByRole("button", { name: "Browse mods" }));
    await user.click(screen.getByRole("button", { name: "Settings" }));
    expect(screen.getByRole("textbox", { name: "Game directory" })).toHaveValue(
      "D:\\Games\\Tactical Annihilation",
    );
  });
});
