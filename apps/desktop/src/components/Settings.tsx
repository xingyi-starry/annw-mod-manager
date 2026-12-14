import { useEffect, useRef, useState } from "react";
import type { AppUpdate, Settings as SettingsModel } from "../api";
import {
  checkAppUpdates,
  chooseGameDirectory,
  clearCache,
  formatBytes,
  isTauriRuntime,
} from "../api";
import { useI18n, type Language } from "../i18n";
import { displayPath } from "../paths";
import { ErrorAlert } from "./ErrorAlert";
import { Icon } from "./Icon";

export function Settings({
  settings,
  gameRoot,
  onSelectGameRoot,
  onSave,
}: {
  settings: SettingsModel;
  gameRoot?: string;
  onSelectGameRoot: (root: string) => Promise<void>;
  onSave: (settings: SettingsModel) => Promise<void>;
}) {
  const { t, language } = useI18n();
  const [draft, setDraft] = useState(settings);
  const [root, setRoot] = useState(() => displayPath(gameRoot ?? ""));
  const [selectingRoot, setSelectingRoot] = useState(false);
  const saveQueue = useRef(Promise.resolve());
  const latestDraft = useRef(settings);
  const [checking, setChecking] = useState(false);
  const [update, setUpdate] = useState<AppUpdate>();
  const [clearing, setClearing] = useState(false);
  const [cacheMessage, setCacheMessage] = useState("");
  const [error, setError] = useState<unknown>();
  useEffect(() => {
    latestDraft.current = {
      ...latestDraft.current,
      cacheBytes: settings.cacheBytes,
      cachePath: settings.cachePath,
    };
    setDraft(latestDraft.current);
  }, [settings.cacheBytes, settings.cachePath]);
  useEffect(() => setRoot(displayPath(gameRoot ?? "")), [gameRoot]);
  async function chooseGameRoot(next = root.trim()) {
    if (!next || displayPath(next) === displayPath(gameRoot ?? "")) return;
    setSelectingRoot(true);
    setError(undefined);
    try {
      await onSelectGameRoot(next);
    } catch (cause) {
      setError(cause);
    } finally {
      setSelectingRoot(false);
    }
  }
  function save(change: Partial<SettingsModel>) {
    const next = { ...latestDraft.current, ...change };
    latestDraft.current = next;
    setDraft(next);
    setError(undefined);
    saveQueue.current = saveQueue.current
      .then(() => onSave(next))
      .catch(setError);
  }
  async function browseDirectory() {
    setError(undefined);
    try {
      const path = await chooseGameDirectory();
      if (path) {
        setRoot(displayPath(path));
        await chooseGameRoot(path);
      }
    } catch (cause) {
      setError(cause);
    }
  }
  async function check() {
    setChecking(true);
    setError(undefined);
    try {
      setUpdate(await checkAppUpdates());
    } catch (cause) {
      setError(cause);
    } finally {
      setChecking(false);
    }
  }
  async function clean() {
    setClearing(true);
    setError(undefined);
    setCacheMessage("");
    try {
      const result = await clearCache();
      const next = {
        ...draft,
        cacheBytes: Math.max(0, draft.cacheBytes - result.freedBytes),
      };
      await onSave(next);
      setDraft(next);
      setCacheMessage(
        t("cacheCleared", { size: formatBytes(result.freedBytes, language) }),
      );
    } catch (cause) {
      setError(cause);
    } finally {
      setClearing(false);
    }
  }
  async function openDownload() {
    if (!update?.downloadUrl) return;
    if (isTauriRuntime()) {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(update.downloadUrl);
    } else window.open(update.downloadUrl, "_blank", "noopener,noreferrer");
  }
  return (
    <>
      <div className="page-heading">
        <div>
          <h1>{t("settings")}</h1>
        </div>
      </div>
      <div className="settings-form">
        <section className="settings-section">
          <div className="settings-section-heading">
            <div className="settings-section-icon">
              <Icon name="folder" />
            </div>
            <div>
              <h2>{t("gameDirectory")}</h2>
            </div>
          </div>
          <div className="settings-control full-control">
            <label htmlFor="settings-game-root">{t("gameDirectory")}</label>
            <div className="input-action">
              <input
                id="settings-game-root"
                value={root}
                placeholder={t("manualPath")}
                onChange={(event) => setRoot(event.target.value)}
                onBlur={() => void chooseGameRoot()}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void chooseGameRoot();
                  }
                }}
              />
              <button
                className="button secondary compact"
                type="button"
                disabled={selectingRoot}
                aria-label={t("chooseDirectory")}
                title={t("chooseDirectory")}
                onClick={() => void browseDirectory()}
              >
                <Icon name="folder" />
              </button>
            </div>
          </div>
        </section>
        <section className="settings-section">
          <div className="settings-section-heading">
            <div className="settings-section-icon">
              <Icon name="globe" />
            </div>
            <div>
              <h2>{t("language")}</h2>
            </div>
          </div>
          <div
            className="language-options"
            role="radiogroup"
            aria-label={t("language")}
          >
            {(["en", "zh"] as Language[]).map((item) => (
              <button
                key={item}
                type="button"
                role="radio"
                aria-checked={draft.language === item}
                className={`language-option ${draft.language === item ? "selected" : ""}`}
                onClick={() => save({ language: item })}
              >
                <span>{item === "en" ? "EN" : "中"}</span>
                {t(item === "en" ? "english" : "chinese")}
                {draft.language === item && <Icon name="check" size={16} />}
              </button>
            ))}
          </div>
        </section>
        <section className="settings-section">
          <div className="settings-section-heading">
            <div className="settings-section-icon">
              <Icon name="globe" />
            </div>
            <div>
              <h2>{t("apiHost")}</h2>
            </div>
          </div>
          <div className="settings-control full-control">
            <label htmlFor="api-host">{t("apiHost")}</label>
            <input
              id="api-host"
              type="url"
              onBlur={(event) => {
                const apiHost = event.target.value.trim().replace(/\/+$/, "");
                if (apiHost !== latestDraft.current.apiHost) save({ apiHost });
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") event.currentTarget.blur();
              }}
              value={draft.apiHost}
              placeholder={t("apiHostPlaceholder")}
              onChange={(event) =>
                setDraft({ ...draft, apiHost: event.target.value })
              }
            />
          </div>
        </section>
        <section className="settings-section">
          <div className="settings-section-heading">
            <div className="settings-section-icon">
              <Icon name="download" />
            </div>
            <div>
              <h2>{t("appUpdates")}</h2>
            </div>
            <button
              className="switch"
              type="button"
              role="switch"
              aria-checked={draft.checkAppUpdates}
              aria-label={t("appUpdates")}
              onClick={() => save({ checkAppUpdates: !draft.checkAppUpdates })}
            >
              <span />
            </button>
          </div>
          <div className="update-check-row">
            <button
              className="button secondary compact"
              type="button"
              onClick={() => void check()}
              disabled={checking}
            >
              <Icon name="refresh" className={checking ? "spin" : ""} />
              {checking ? t("checking") : t("checkNow")}
            </button>
            {update && (
              <div
                className={`update-result ${update.available ? "available" : ""}`}
              >
                <Icon name={update.available ? "spark" : "check"} size={17} />
                <span>
                  {update.available
                    ? t("updateAvailable", { version: update.version ?? "" })
                    : t("upToDate")}
                </span>
                {update.available && (
                  <>
                    <span className="badge neutral">
                      {t("manualDownloadOnly")}
                    </span>
                    <button
                      className="button quiet compact"
                      type="button"
                      onClick={() => void openDownload()}
                    >
                      {t("openDownload")}
                      <Icon name="external" size={14} />
                    </button>
                  </>
                )}
              </div>
            )}
          </div>
        </section>
        <section className="settings-section">
          <div className="settings-section-heading">
            <div className="settings-section-icon">
              <Icon name="box" />
            </div>
            <div>
              <h2>{t("cache")}</h2>
            </div>
            <button
              className="button secondary compact"
              type="button"
              disabled={clearing || draft.cacheBytes === 0}
              onClick={() => void clean()}
            >
              <Icon name="trash" />
              {clearing ? t("clearing") : t("clearCache")}
            </button>
          </div>
          <div className="cache-row">
            <div>
              <span>{t("cacheSize")}</span>
              <strong>{formatBytes(draft.cacheBytes, language)}</strong>
            </div>
            <code>{draft.cachePath}</code>
          </div>
          {cacheMessage && (
            <p className="success-message" role="status">
              <Icon name="check" />
              {cacheMessage}
            </p>
          )}
        </section>
        {error ? <ErrorAlert error={error} /> : null}
      </div>
    </>
  );
}
