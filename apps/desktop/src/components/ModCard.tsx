import type { InstalledMod, RemoteMod } from "../api";
import { formatBytes } from "../api";
import { availableAction, defaultVersion } from "../actions";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";

const colors: Record<string, string> = {
  "annw-rebalanced": "green",
  "annw-core": "blue",
  "skirmish-plus": "purple",
};
export function ModCard({
  mod,
  onOpen,
  installed,
  checked,
  busy,
  canInstall,
  onToggle,
  onInstall,
}: {
  mod: RemoteMod;
  onOpen: () => void;
  installed?: InstalledMod;
  checked: boolean;
  busy: boolean;
  canInstall: boolean;
  onToggle: () => void;
  onInstall: (modId: string, version: string) => void;
}) {
  const { t, language } = useI18n();
  const latest = defaultVersion(mod);
  const action = availableAction(mod, installed);
  if (!latest) return null;
  return (
    <article className={`mod-card ${checked ? "selected" : ""}`}>
      <input
        className="mod-select"
        type="checkbox"
        aria-label={t("selectMod", { name: mod.name })}
        checked={checked}
        disabled={busy || !canInstall || !action}
        onChange={onToggle}
      />
      <button
        className="mod-card-main"
        onClick={onOpen}
        aria-label={`${t("details")}: ${mod.name}`}
      >
        <div className={`mod-logo ${colors[mod.id] ?? "orange"}`}>
          <span>
            {mod.name
              .split(/\s|\+/)
              .map((part) => part[0])
              .join("")
              .slice(0, 2)
              .toUpperCase()}
          </span>
          <div className="logo-grid" />
        </div>
        <div className="mod-card-copy">
          <div className="mod-title-row">
            <h3>{mod.name}</h3>
            {latest.channel === "prerelease" && (
              <span className="badge neutral">{t("prerelease")}</span>
            )}
          </div>
          <div className="mod-author">{mod.author}</div>
          <p>{mod.summary}</p>
          <div className="tag-list">
            {mod.tags.map((tag) => (
              <span className="tag" key={tag}>
                {tag}
              </span>
            ))}
          </div>
        </div>
      </button>
      <div className="mod-card-footer">
        <span className="version-chip">v{latest.version}</span>
        <span className="mod-size">{formatBytes(latest.size, language)}</span>
        <button onClick={onOpen} className="button quiet compact">
          {t("details")}
          <Icon name="arrow" size={15} />
        </button>
        {action ? (
          <button
            className="button primary compact"
            disabled={busy || !canInstall}
            aria-label={t(
              action.kind === "update" ? "updateMod" : "installMod",
              { name: mod.name },
            )}
            onClick={() => onInstall(mod.id, action.version)}
          >
            <Icon name="download" size={15} />
            {t(action.kind)}
          </button>
        ) : (
          <span className="status-badge complete">{t("installed")}</span>
        )}
      </div>
    </article>
  );
}
