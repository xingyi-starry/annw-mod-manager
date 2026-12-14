import type { GameContext, Health, InstalledMod } from "../api";
import { useI18n } from "../i18n";
import { displayPath } from "../paths";
import { Icon } from "./Icon";

const healthIcon: Record<Health, "check" | "warning" | "close" | "info"> = {
  complete: "check",
  modified: "info",
  missing: "warning",
  conflict: "close",
};
export function Installed({
  installed,
  game,
  busy,
  onBrowse,
  onVerify,
  onUninstall,
  onUpdate,
}: {
  installed: InstalledMod[];
  game?: GameContext;
  busy: boolean;
  onBrowse: () => void;
  onVerify: () => void;
  onUninstall: (id: string) => void;
  onUpdate: (id: string, version: string) => void;
}) {
  const { t } = useI18n();
  return (
    <>
      <div className="page-heading">
        <div>
          <h1>{t("installed")}</h1>
        </div>
        <button
          className="button secondary"
          onClick={onVerify}
          disabled={busy || !installed.length}
        >
          <Icon name="shield" className={busy ? "spin" : ""} />
          {busy ? t("verifying") : t("verifyAll")}
        </button>
      </div>
      <section className="runtime-panel">
        <div className="runtime-heading">
          <div className="runtime-logo">
            <Icon name="box" size={25} />
          </div>
          <div>
            <div className="runtime-name">
              <h2>{t("runtime")}</h2>
              <span
                className={`status-badge ${game?.bepInEx.healthy ? "healthy" : "danger"}`}
              >
                <span />
                {game?.bepInEx.installed
                  ? t("runtimeReady")
                  : t("runtimeMissing")}
              </span>
            </div>
          </div>
        </div>
        <div className="runtime-metadata">
          <div>
            <span>{t("runtimeVersion")}</span>
            <strong>{game?.bepInEx.version ?? "—"}</strong>
          </div>
          <div>
            <span>{t("architecture")}</span>
            <strong>{game?.bepInEx.architecture ?? "x64"}</strong>
          </div>
          <div>
            <span>{t("runtimePath")}</span>
            <code>{displayPath(game?.bepInEx.path ?? "—")}</code>
          </div>
        </div>
      </section>
      <div className="section-heading">
        <h2>{t("installed")}</h2>
        <span className="count-label">
          {t("installedCount", { count: installed.length })}
        </span>
      </div>
      {installed.length ? (
        <div className="installed-list">
          {installed.map((mod) => (
            <article className="installed-row" key={mod.id}>
              <div className="installed-avatar">
                {mod.name.slice(0, 2).toUpperCase()}
              </div>
              <div className="installed-info">
                <div className="installed-name">
                  <h3>{mod.name}</h3>
                  <span className="version-chip">v{mod.version}</span>
                  <span className={`status-badge ${mod.health}`}>
                    <Icon name={healthIcon[mod.health]} size={12} />
                    {t(mod.health)}
                  </span>
                </div>
                <div className="installed-sub">
                  <span>{t(mod.source)}</span>
                  <span>·</span>
                  <code title={displayPath(mod.path)}>{displayPath(mod.path)}</code>
                </div>
              </div>
              <div className="installed-actions">
                {mod.latestVersion && mod.latestVersion !== mod.version && (
                  <button
                    className="button primary compact"
                    onClick={() => onUpdate(mod.id, mod.latestVersion!)}
                  >
                    <Icon name="download" size={15} />
                    {t("update")} {mod.latestVersion}
                  </button>
                )}
                <button
                  className="button ghost compact danger-text"
                  onClick={() => onUninstall(mod.id)}
                >
                  <Icon name="trash" size={15} />
                  {t("uninstall")}
                </button>
              </div>
            </article>
          ))}
        </div>
      ) : (
        <div className="empty-state">
          <div className="empty-icon">
            <Icon name="box" size={28} />
          </div>
          <h3>{t("noInstalled")}</h3>
          <button className="button secondary" onClick={onBrowse}>
            {t("browse")}
          </button>
        </div>
      )}
    </>
  );
}
