import { useEffect, useState } from "react";
import type {
  GameContext,
  Health,
  InstallSelection,
  InstalledMod,
} from "../api";
import { useI18n } from "../i18n";
import { displayPath } from "../paths";
import { Icon } from "./Icon";
import { SelectionBar } from "./SelectionBar";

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
  verifying,
  onInstallMany,
  runtimeVersions,
  runtimeBusy,
  onInstallRuntime,
  onUninstallRuntime,
  onBrowse,
  onVerify,
  onUninstall,
  onUpdate,
}: {
  installed: InstalledMod[];
  game?: GameContext;
  busy: boolean;
  verifying: boolean;
  onInstallMany: (selections: InstallSelection[]) => void;
  runtimeVersions: string[];
  runtimeBusy: boolean;
  onInstallRuntime: (version: string) => void;
  onUninstallRuntime: () => void;
  onBrowse: () => void;
  onVerify: () => void;
  onUninstall: (id: string) => void;
  onUpdate: (id: string, version: string) => void;
}) {
  const { t } = useI18n();
  const runtime = game?.bepInEx;
  const [selection, setSelection] = useState<string[]>([]);
  const updates = installed.filter(
    (mod) => mod.latestVersion && mod.latestVersion !== mod.version,
  );
  const selectedUpdates = updates.filter((mod) => selection.includes(mod.id));
  useEffect(() => {
    setSelection((current) =>
      current.filter((id) =>
        installed.some(
          (mod) =>
            mod.id === id &&
            mod.latestVersion &&
            mod.latestVersion !== mod.version,
        ),
      ),
    );
  }, [installed]);
  const [runtimeVersion, setRuntimeVersion] = useState(
    runtimeVersions[0] ?? "",
  );
  useEffect(() => {
    setRuntimeVersion((current) =>
      runtimeVersions.includes(current) ? current : (runtimeVersions[0] ?? ""),
    );
  }, [runtimeVersions]);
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
          <Icon name="shield" className={verifying ? "spin" : ""} />
          {verifying ? t("verifying") : t("verifyAll")}
        </button>
      </div>
      <section className="runtime-panel" aria-label={t("runtime")}>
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
                {t(
                  !game?.bepInEx.installed
                    ? "runtimeMissing"
                    : game.bepInEx.healthy
                      ? "runtimeReady"
                      : "runtimeIncomplete",
                )}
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
        {!game ? (
          <p>{t("selectGameFirst")}</p>
        ) : (
          <>
            <div className="runtime-controls">
              <label htmlFor="runtime-version">{t("runtimeVersion")}</label>
              <div className="input-action">
                <select
                  id="runtime-version"
                  value={runtimeVersion}
                  disabled={runtimeBusy || runtimeVersions.length === 0}
                  onChange={(event) => setRuntimeVersion(event.target.value)}
                >
                  {runtimeVersions.length === 0 && (
                    <option value="">{t("runtimeUnavailable")}</option>
                  )}
                  {runtimeVersions.map((version) => (
                    <option key={version} value={version}>
                      {version}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="button primary compact"
                  disabled={runtimeBusy || !runtimeVersion}
                  onClick={() => onInstallRuntime(runtimeVersion)}
                >
                  <Icon name="download" />
                  {t(runtime?.installed ? "runtimeRepair" : "runtimeInstall")}
                </button>
                <button
                  type="button"
                  className="button secondary compact"
                  disabled={runtimeBusy || !runtime?.managed}
                  onClick={onUninstallRuntime}
                >
                  <Icon name="trash" />
                  {t("runtimeUninstall")}
                </button>
              </div>
            </div>
            {runtimeVersions.length === 0 && (
              <p>{t("runtimeUnavailableHint")}</p>
            )}
            {runtime?.installed && !runtime.managed && (
              <p>{t("runtimeUnmanaged")}</p>
            )}
            <p>{t("runtimeUninstallHint")}</p>
          </>
        )}
      </section>
      <div className="section-heading">
        <h2>{t("installed")}</h2>
        <span className="count-label">
          {t("installedCount", { count: installed.length })}
        </span>
      </div>
      {updates.length > 0 && (
        <SelectionBar
          count={selectedUpdates.length}
          allSelected={selectedUpdates.length === updates.length}
          someSelected={selectedUpdates.length > 0}
          disabled={busy || !game}
          onToggleAll={() =>
            setSelection(
              selectedUpdates.length === updates.length
                ? []
                : updates.map((mod) => mod.id),
            )
          }
          onInstall={() =>
            onInstallMany(
              selectedUpdates.map((mod) => ({
                modId: mod.id,
                version: mod.latestVersion!,
              })),
            )
          }
        />
      )}
      {installed.length ? (
        <div className="installed-list">
          {installed.map((mod) => (
            <article className="installed-row" key={mod.id}>
              {updates.length > 0 && (
                <input
                  className="installed-select"
                  type="checkbox"
                  checked={selectedUpdates.some((item) => item.id === mod.id)}
                  aria-label={t("selectMod", { name: mod.name })}
                  disabled={
                    busy ||
                    !mod.latestVersion ||
                    mod.latestVersion === mod.version
                  }
                  onChange={() =>
                    setSelection((current) =>
                      current.includes(mod.id)
                        ? current.filter((id) => id !== mod.id)
                        : [...current, mod.id],
                    )
                  }
                />
              )}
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
                  <code title={displayPath(mod.path)}>
                    {displayPath(mod.path)}
                  </code>
                </div>
              </div>
              <div className="installed-actions">
                <button
                  className="button primary compact"
                  onClick={() => onUpdate(mod.id, mod.latestVersion!)}
                  disabled={
                    busy ||
                    !mod.latestVersion ||
                    mod.latestVersion === mod.version
                  }
                  aria-label={t("updateMod", { name: mod.name })}
                >
                  <Icon name="download" size={15} />
                  {t("update")}
                </button>
                <button
                  className="button ghost compact danger-text"
                  onClick={() => onUninstall(mod.id)}
                  disabled={busy}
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
