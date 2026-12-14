import type { RemoteMod } from "../api";
import { formatBytes } from "../api";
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
}: {
  mod: RemoteMod;
  onOpen: () => void;
}) {
  const { t, language } = useI18n();
  const latest = mod.versions[0];
  return (
    <article className="mod-card">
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
      </div>
    </article>
  );
}
