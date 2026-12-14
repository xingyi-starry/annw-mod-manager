import { useEffect, useMemo, useState } from "react";
import type {
  GameContext,
  InstalledMod,
  InstallSelection,
  ModVersion,
  RemoteMod,
} from "../api";
import { formatBytes, isTauriRuntime } from "../api";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";
import { ModCard } from "./ModCard";
import { availableAction, defaultVersion } from "../actions";
import { SelectionBar } from "./SelectionBar";

export function Browse({
  mods,
  installed,
  game,
  onRefresh,
  refreshing,
  onPlan,
  onInstallMany,
  busy,
}: {
  mods: RemoteMod[];
  installed: InstalledMod[];
  game?: GameContext;
  onRefresh: () => void;
  refreshing: boolean;
  onPlan: (modId: string, version: string) => void;
  onInstallMany: (selections: InstallSelection[]) => void;
  busy: boolean;
}) {
  const { t } = useI18n();
  const [query, setQuery] = useState("");
  const [tag, setTag] = useState("");
  const [selection, setSelection] = useState<string[]>([]);
  const [selectedId, setSelectedId] = useState<string>();
  const selected = mods.find((mod) => mod.id === selectedId);
  const tags = useMemo(
    () => [...new Set(mods.flatMap((mod) => mod.tags))].sort(),
    [mods],
  );
  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return mods.filter(
      (mod) =>
        (!tag || mod.tags.includes(tag)) &&
        (!needle ||
          `${mod.name} ${mod.author} ${mod.summary} ${mod.description}`
            .toLowerCase()
            .includes(needle)),
    );
  }, [mods, query, tag]);

  const actions = mods.flatMap((mod) => {
    const action = availableAction(
      mod,
      installed.find((item) => item.id === mod.id),
    );
    return action ? [action] : [];
  });
  const selectedActions = actions.filter((action) =>
    selection.includes(action.modId),
  );
  const visibleActions = actions.filter((action) =>
    filtered.some((mod) => mod.id === action.modId),
  );
  const allSelected =
    visibleActions.length > 0 &&
    visibleActions.every((action) => selection.includes(action.modId));
  useEffect(() => {
    setSelection((current) =>
      current.filter((id) =>
        mods.some(
          (mod) =>
            mod.id === id &&
            availableAction(
              mod,
              installed.find((item) => item.id === id),
            ),
        ),
      ),
    );
  }, [mods, installed]);
  function toggle(id: string) {
    setSelection((current) =>
      current.includes(id)
        ? current.filter((item) => item !== id)
        : [...current, id],
    );
  }

  if (selected)
    return (
      <ModDetail
        mod={selected}
        installed={installed.find((item) => item.id === selected.id)}
        game={game}
        onBack={() => setSelectedId(undefined)}
        onPlan={onPlan}
        busy={busy}
      />
    );
  return (
    <>
      <div className="page-heading">
        <div>
          <h1>{t("browse")}</h1>
        </div>
        <div className="heading-actions">
          <span className="count-label">
            {t("results", { count: filtered.length })}
          </span>
          <button
            className="button ghost compact"
            onClick={onRefresh}
            disabled={refreshing}
            aria-busy={refreshing}
          >
            <Icon
              name="refresh"
              size={16}
              className={refreshing ? "spin" : ""}
            />
            {t("refresh")}
          </button>
        </div>
      </div>
      <div className="browse-tools">
        <div className="search-box">
          <Icon name="search" size={19} />
          <input
            type="search"
            aria-label={t("search")}
            placeholder={t("searchPlaceholder")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
          {query && (
            <button
              className="icon-button clear-search"
              aria-label={t("clearSearch")}
              onClick={() => setQuery("")}
            >
              <Icon name="close" size={15} />
            </button>
          )}
        </div>
      </div>
      {tags.length > 0 && (
        <div className="filter-row" aria-label={t("tags")}>
          {tags.map((item) => (
            <button
              key={item}
              className={`filter-pill ${tag === item ? "active" : ""}`}
              aria-pressed={tag === item}
              onClick={() => setTag(tag === item ? "" : item)}
            >
              {item}
            </button>
          ))}
        </div>
      )}
      {actions.length > 0 && (
        <SelectionBar
          count={selectedActions.length}
          allSelected={allSelected}
          someSelected={visibleActions.some((action) =>
            selection.includes(action.modId),
          )}
          disabled={busy || !game}
          onToggleAll={() =>
            setSelection((current) =>
              allSelected
                ? current.filter(
                    (id) =>
                      !visibleActions.some((action) => action.modId === id),
                  )
                : [
                    ...new Set([
                      ...current,
                      ...visibleActions.map((action) => action.modId),
                    ]),
                  ],
            )
          }
          onInstall={() =>
            onInstallMany(
              selectedActions.map(({ modId, version }) => ({ modId, version })),
            )
          }
        />
      )}
      {filtered.length ? (
        <div className="mod-grid">
          {filtered.map((mod) => (
            <ModCard
              key={mod.id}
              mod={mod}
              onOpen={() => setSelectedId(mod.id)}
              installed={installed.find((item) => item.id === mod.id)}
              checked={selectedActions.some(
                (action) => action.modId === mod.id,
              )}
              busy={busy}
              canInstall={Boolean(game)}
              onToggle={() => toggle(mod.id)}
              onInstall={onPlan}
            />
          ))}
        </div>
      ) : (
        <div className="empty-state">
          <div className="empty-icon">
            <Icon name="search" size={28} />
          </div>
          <h3>{t("noResults")}</h3>
          <button
            className="button secondary"
            onClick={() => {
              setQuery("");
              setTag("");
            }}
          >
            {t("clearFilters")}
          </button>
        </div>
      )}
    </>
  );
}

function dependencyMatches(version: ModVersion, game?: GameContext): boolean {
  if (!game) return false;
  return (
    version.gameVersions.includes(game.version) &&
    (!game.bepInEx.version ||
      version.bepInExVersions.includes(game.bepInEx.version)) &&
    (!version.assemblySha256s.length ||
      version.assemblySha256s.some(
        (sha) => sha.toLowerCase() === game.assemblySha256.toLowerCase(),
      ))
  );
}

function ModDetail({
  mod,
  installed,
  game,
  onBack,
  onPlan,
  busy,
}: {
  mod: RemoteMod;
  installed?: InstalledMod;
  game?: GameContext;
  onBack: () => void;
  onPlan: (modId: string, version: string) => void;
  busy: boolean;
}) {
  const { t, language } = useI18n();
  const [version, setVersion] = useState(defaultVersion(mod)!.version);
  const selected =
    mod.versions.find((item) => item.version === version) ?? mod.versions[0];
  const compatible = dependencyMatches(selected, game);
  return (
    <div className="detail-page">
      <button className="back-button" onClick={onBack}>
        <span className="back-arrow">
          <Icon name="arrow" size={16} />
        </span>
        {t("backToMods")}
      </button>
      <div className="detail-hero">
        <div
          className={`mod-logo large ${mod.id === "annw-core" ? "blue" : mod.id === "skirmish-plus" ? "purple" : "green"}`}
        >
          <span>{mod.name.slice(0, 2).toUpperCase()}</span>
          <div className="logo-grid" />
        </div>
        <div>
          <div className="eyebrow">{mod.tags.join(" · ")}</div>
          <h1>{mod.name}</h1>
          <p className="detail-byline">
            {t("by")} <strong>{mod.author}</strong>
            <span>·</span>
            {mod.license}
          </p>
        </div>
        <button
          className="button primary install-top"
          onClick={() => onPlan(mod.id, selected.version)}
          disabled={!game || busy}
        >
          <Icon name="download" />
          {installed ? t("update") : t("install")}
        </button>
      </div>
      <div className="detail-layout">
        <div className="detail-main">
          <section className="content-card">
            <h2>{t("details")}</h2>
            <p className="description">{mod.description}</p>
            <div className="project-links">
              <a
                href={mod.homepage}
                target="_blank"
                rel="noreferrer"
                onClick={openExternal}
              >
                {t("homepage")}
                <Icon name="external" size={15} />
              </a>
              <span>
                <Icon name="shield" size={15} />
                {mod.license}
              </span>
            </div>
          </section>
          {(selected.dependencies.length > 0 ||
            selected.conflicts.length > 0) && (
            <section className="content-card">
              {selected.dependencies.length > 0 && (
                <DependencyList
                  title={t("dependencies")}
                  values={selected.dependencies}
                />
              )}
              {selected.conflicts.length > 0 && (
                <DependencyList
                  title={t("conflicts")}
                  values={selected.conflicts}
                  conflict
                />
              )}
            </section>
          )}
          <section className="content-card">
            <div className="section-title">
              <h2>{t("files")}</h2>
              <span>{t("fileCount", { count: selected.files.length })}</span>
            </div>
            <div className="file-list">
              {selected.files.map((file) => (
                <div className="file-row" key={file.path}>
                  <Icon name="box" size={17} />
                  <div>
                    <code>{file.path}</code>
                    <small>SHA-256 {file.sha256.slice(0, 12)}…</small>
                  </div>
                  <span>{formatBytes(file.size, language)}</span>
                </div>
              ))}
            </div>
          </section>
        </div>
        <aside className="detail-sidebar">
          <section className="content-card version-card">
            <label htmlFor="mod-version">{t("selectVersion")}</label>
            <select
              id="mod-version"
              value={version}
              onChange={(event) => setVersion(event.target.value)}
            >
              {mod.versions.map((item) => (
                <option key={item.version} value={item.version}>
                  {item.version} · {t(item.channel)}
                </option>
              ))}
            </select>
            <dl className="metadata-list">
              <div>
                <dt>{t("packageSize")}</dt>
                <dd>{formatBytes(selected.size, language)}</dd>
              </div>
              <div>
                <dt>{t("published")}</dt>
                <dd>{selected.publishedAt}</dd>
              </div>
              <div>
                <dt>{t("releaseChannel")}</dt>
                <dd>{t(selected.channel)}</dd>
              </div>
            </dl>
            <button
              className="button primary full"
              onClick={() => onPlan(mod.id, selected.version)}
              disabled={!game || busy}
            >
              <Icon name="download" />
              {t("installVersion", { version: selected.version })}
            </button>
          </section>
          <section
            className={`compatibility-card ${compatible ? "is-compatible" : "has-warning"}`}
          >
            <div className="compatibility-title">
              <Icon name={compatible ? "shield" : "warning"} />
              <h3>{t("compatibility")}</h3>
            </div>
            {compatible ? (
              <strong>{t("compatible")}</strong>
            ) : (
              <ul>
                <li>
                  {t("gameCompatibility", {
                    versions: selected.gameVersions.join(", "),
                  })}
                </li>
                <li>
                  {t("runtimeCompatibility", {
                    versions: selected.bepInExVersions.join(", "),
                  })}
                </li>
                <li>
                  {selected.assemblySha256s.length &&
                  game &&
                  !selected.assemblySha256s.some(
                    (sha) =>
                      sha.toLowerCase() === game.assemblySha256.toLowerCase(),
                  )
                    ? t("assemblyMismatch")
                    : t("assemblyNotListed")}
                </li>
              </ul>
            )}
          </section>
        </aside>
      </div>
    </div>
  );
}

async function openExternal(event: React.MouseEvent<HTMLAnchorElement>) {
  const url = event.currentTarget.href;
  if (!isTauriRuntime()) return;
  event.preventDefault();
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}

function DependencyList({
  title,
  values,
  conflict,
}: {
  title: string;
  values: ModVersion["dependencies"];
  conflict?: boolean;
}) {
  const { t } = useI18n();
  return (
    <div className="dependency-group">
      <h3>{title}</h3>
      {values.length ? (
        values.map((dependency) => (
          <div className="dependency-row" key={dependency.id}>
            <span
              className={`dependency-dot ${conflict ? "conflict-dot" : ""}`}
            />
            <strong>{dependency.name}</strong>
            <code>
              {dependency.version === "*"
                ? dependency.version
                : `v${dependency.version}`}
            </code>
          </div>
        ))
      ) : (
        <p className="none-text">{t("none")}</p>
      )}
    </div>
  );
}
