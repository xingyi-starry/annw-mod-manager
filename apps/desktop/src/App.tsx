import { useCallback, useEffect, useRef, useState } from "react";
import type {
  BootstrapData,
  CompatibilityWarning,
  InstallSelection,
  InstallPlan,
  OperationProgress,
  OperationResult,
  Settings as SettingsModel,
} from "./api";
import {
  bootstrap,
  installMod,
  onOperationProgress,
  planInstall,
  planInstallMany,
  refreshLocalState,
  BackendError,
  planRuntimeInstall,
  planRuntimeUninstall,
  planUninstall,
  refreshRegistry,
  selectGameRoot,
  uninstallMod,
  updateSettings,
  verifyInstallation,
  checkAppUpdates,
} from "./api";
import { useI18n } from "./i18n";
import { Browse } from "./components/Browse";
import { ErrorAlert } from "./components/ErrorAlert";
import { Icon, type IconName } from "./components/Icon";
import { Installed } from "./components/Installed";
import { OperationToast } from "./components/OperationToast";
import { PlanDialog, type PlanRequest } from "./components/PlanDialog";
import { Settings } from "./components/Settings";
import { CompatibilityNotice } from "./components/CompatibilityNotice";

type Tab = "browse" | "installed" | "settings";
export default function App() {
  const { t, language, setLanguage } = useI18n();
  const [tab, setTab] = useState<Tab>("browse");
  const [data, setData] = useState<BootstrapData>();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<unknown>();
  const [notice, setNotice] = useState("");
  const [refreshing, setRefreshing] = useState(false);
  const [plan, setPlan] = useState<PlanRequest>();
  const [planning, setPlanning] = useState(false);
  const workInProgress = useRef(false);
  const [pendingSelections, setPendingSelections] = useState<
    InstallSelection[]
  >([]);
  const [warnings, setWarnings] = useState<CompatibilityWarning[]>([]);
  const [operation, setOperation] = useState<OperationProgress>();
  const [verifying, setVerifying] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError(undefined);
    try {
      const result = await bootstrap();
      setData({ ...result, settings: { ...result.settings, language } });
      // Render local state immediately; slow/offline metadata never blocks navigation.
      void refreshRegistry()
        .then(async (remote) => {
          setData((current) => (current ? { ...current, ...remote } : current));
          const local = await refreshLocalState();
          setData((current) => (current ? { ...current, ...local } : current));
        })
        .catch(() => undefined);
    } catch (cause) {
      setError(cause);
    } finally {
      setLoading(false);
    }
  }, [language]);

  useEffect(() => {
    void load();
  }, []); // bootstrap once; language is a display preference, not game state
  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    void onOperationProgress((event) => {
      if (active) setOperation(event);
    }).then((dispose) => {
      if (active) unlisten = dispose;
      else dispose();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);
  useEffect(() => {
    if (!data?.settings.checkAppUpdates) return;
    void checkAppUpdates()
      .then((update) => {
        if (update.available && update.version)
          setNotice(t("updateFoundOnStartup", { version: update.version }));
      })
      .catch(() => undefined);
  }, [data?.settings.checkAppUpdates]);

  async function withErrors(action: () => Promise<void>) {
    setError(undefined);
    try {
      await action();
    } catch (cause) {
      setError(cause);
    }
  }
  async function refresh() {
    if (workInProgress.current) return;
    workInProgress.current = true;
    setRefreshing(true);
    await withErrors(async () => {
      const result = await refreshRegistry();
      const local = await refreshLocalState();
      setData((current) =>
        current ? { ...current, ...result, ...local } : current,
      );
      setNotice(t("metadataDone"));
    });
    setRefreshing(false);
    workInProgress.current = false;
  }
  async function chooseRoot(root: string) {
    await withErrors(async () => {
      const result = await selectGameRoot(root);
      setData({ ...result, settings: { ...result.settings, language } });
    });
  }
  function releaseWork() {
    workInProgress.current = false;
    setPlanning(false);
  }
  async function reloadLocal() {
    const local = await refreshLocalState();
    setData((current) => (current ? { ...current, ...local } : current));
  }
  function installedNotice(next: InstallPlan, selections: InstallSelection[]) {
    if (selections.length > 1) {
      setNotice(t("installManyDone", { count: selections.length }));
      return;
    }
    const id = next.modId;
    const name =
      id === "bepinex"
        ? "BepInEx"
        : (data?.mods.find((mod) => mod.id === id)?.name ?? id);
    setNotice(
      t(
        data?.installed.some((mod) => mod.id === id)
          ? "updateSuccess"
          : "installSuccess",
        { name, version: next.version },
      ),
    );
  }
  async function startInstall(
    selections: InstallSelection[],
    runtimeVersion?: string,
  ) {
    if (workInProgress.current) return;
    workInProgress.current = true;
    setPlanning(true);
    setError(undefined);
    setWarnings([]);
    setNotice("");
    let awaitingConflict = false;
    try {
      const next =
        runtimeVersion !== undefined
          ? await planRuntimeInstall(runtimeVersion)
          : selections.length === 1
            ? await planInstall(selections[0].modId, selections[0].version)
            : await planInstallMany(selections);
      setWarnings(next.warnings);
      if (next.conflicts.length) {
        setPendingSelections(selections);
        setPlan({ kind: "install", plan: next });
        awaitingConflict = true;
      } else {
        const result = await installMod(next, false);
        if (result.status !== "completed")
          throw new BackendError(
            result.message,
            result.errorCode ?? `transaction-${result.status}`,
          );
        installedNotice(next, selections);
        await reloadLocal();
      }
    } catch (cause) {
      setError(cause);
    } finally {
      if (!awaitingConflict) releaseWork();
    }
  }
  async function prepareInstall(modId: string, version: string) {
    await startInstall([{ modId, version }]);
  }
  async function prepareUninstall(modId: string, runtime = false) {
    if (workInProgress.current) return;
    workInProgress.current = true;
    setPlanning(true);
    setError(undefined);
    try {
      const next = runtime
        ? await planRuntimeUninstall()
        : await planUninstall(modId);
      setPendingSelections([]);
      setPlan({ kind: "uninstall", plan: next });
    } catch (cause) {
      setError(cause);
      releaseWork();
    }
  }
  async function prepareRuntime(uninstall: boolean, version: string) {
    if (uninstall) await prepareUninstall("bepinex", true);
    else await startInstall([], version);
  }
  function cancelOperation() {
    setPlan(undefined);
    setPendingSelections([]);
    releaseWork();
  }
  async function execute(
    request: PlanRequest,
    backup: boolean,
  ): Promise<OperationResult> {
    if (request.kind === "uninstall") return uninstallMod(request.plan);
    return installMod(request.plan, backup);
  }
  async function completeOperation() {
    const completed = plan;
    setPlan(undefined);
    try {
      if (completed?.kind === "uninstall") {
        const id = completed.plan.modId;
        setNotice(
          t("uninstallSuccess", {
            name:
              id === "bepinex"
                ? "BepInEx"
                : (data?.installed.find((mod) => mod.id === id)?.name ?? id),
          }),
        );
      } else if (completed) installedNotice(completed.plan, pendingSelections);
      await reloadLocal();
    } catch (cause) {
      setError(cause);
    } finally {
      setPendingSelections([]);
      releaseWork();
    }
  }
  async function verify() {
    if (workInProgress.current) return;
    workInProgress.current = true;
    setVerifying(true);
    await withErrors(async () => {
      const installed = await verifyInstallation();
      setData((current) => (current ? { ...current, installed } : current));
      setNotice(t("verificationDone"));
    });
    setVerifying(false);
    workInProgress.current = false;
  }
  async function saveSettings(settings: SettingsModel) {
    const saved = await updateSettings(settings);
    setData((current) => (current ? { ...current, settings: saved } : current));
    setLanguage(saved.language);
  }
  const tabs: { id: Tab; label: string; icon: IconName }[] = [
    { id: "browse", label: t("browse"), icon: "box" },
    { id: "installed", label: t("installed"), icon: "download" },
    { id: "settings", label: t("settings"), icon: "settings" },
  ];
  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">
            <svg viewBox="0 0 40 40" aria-hidden="true">
              <path
                d="m20 3 15 8v18l-15 8-15-8V11l15-8Z"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
              />
              <path
                d="m12 27 8-16 8 16M15 22h10"
                fill="none"
                stroke="currentColor"
                strokeWidth="2.5"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </div>
          <div>
            <strong>{t("appName")}</strong>
            <span>{t("appSuffix")}</span>
          </div>
        </div>
        <nav className="main-nav" aria-label={t("mainNavigation")}>
          {tabs.map((item) => (
            <button
              key={item.id}
              className={tab === item.id ? "active" : ""}
              aria-current={tab === item.id ? "page" : undefined}
              onClick={() => setTab(item.id)}
            >
              <Icon name={item.icon} />
              <span>{item.label}</span>
              {item.id === "installed" && data?.installed.length ? (
                <span className="nav-count">{data.installed.length}</span>
              ) : null}
            </button>
          ))}
        </nav>
        <div className="sidebar-bottom">
          <div className="runtime-indicator">
            <small>{t("managerVersion")}</small>
          </div>
        </div>
      </aside>
      <div className="workspace">
        <main>
          {loading ? (
            <div className="loading-page" role="status">
              <span className="large-spinner" />
              <h2>{t("loading")}</h2>
            </div>
          ) : !data ? (
            <div className="loading-page">
              <ErrorAlert error={error} />
              <button className="button primary" onClick={() => void load()}>
                <Icon name="refresh" />
                {t("retry")}
              </button>
            </div>
          ) : (
            <>
              <div className="content-area">
                {error ? (
                  <ErrorAlert
                    error={error}
                    onClose={() => setError(undefined)}
                  />
                ) : null}{" "}
                {notice && (
                  <div className="notice" role="status">
                    <Icon name="check" />
                    <span>{notice}</span>
                    <button
                      className="icon-button"
                      aria-label={t("dismiss")}
                      onClick={() => setNotice("")}
                    >
                      <Icon name="close" size={15} />
                    </button>
                  </div>
                )}
                <CompatibilityNotice warnings={warnings} />
                {tab === "browse" && (
                  <Browse
                    mods={data.mods}
                    installed={data.installed}
                    game={data.game}
                    onRefresh={() => void refresh()}
                    refreshing={refreshing}
                    onPlan={(id, version) => void prepareInstall(id, version)}
                    onInstallMany={(selections) =>
                      void startInstall(selections)
                    }
                    busy={planning || verifying || refreshing}
                  />
                )}{" "}
                {tab === "installed" && (
                  <Installed
                    installed={data.installed}
                    game={data.game}
                    busy={planning || verifying || refreshing}
                    verifying={verifying}
                    onInstallMany={(selections) =>
                      void startInstall(selections)
                    }
                    runtimeVersions={data.runtimeVersions ?? []}
                    runtimeBusy={planning || verifying}
                    onInstallRuntime={(version) =>
                      void prepareRuntime(false, version)
                    }
                    onUninstallRuntime={() => void prepareRuntime(true, "")}
                    onBrowse={() => setTab("browse")}
                    onVerify={() => void verify()}
                    onUninstall={(id) => void prepareUninstall(id)}
                    onUpdate={(id, version) => void prepareInstall(id, version)}
                  />
                )}{" "}
                {tab === "settings" && (
                  <Settings
                    settings={data.settings}
                    gameRoot={data.game?.root}
                    onSelectGameRoot={chooseRoot}
                    onSave={saveSettings}
                  />
                )}
              </div>
            </>
          )}
        </main>
        <footer className="statusbar">
          <div>
            <span className="online-dot" />
            {data?.game
              ? `${t("gameDirectory")}: Tactical Annihilation ${data.game.version}`
              : t("selectGameFirst")}
          </div>
          <div>
            {data?.registry.refreshedAt && (
              <span>
                {t("metadataSource", { source: data.registry.source })}
              </span>
            )}
          </div>
        </footer>
      </div>
      {planning && !plan && (
        <div className="planning-indicator" role="status">
          <span className="spinner" />
          {t("preparing")}
        </div>
      )}
      {plan && (
        <PlanDialog
          request={plan}
          onExecute={execute}
          onDone={() => void completeOperation()}
          onCancel={cancelOperation}
        />
      )}{" "}
      {operation && (
        <OperationToast
          operation={operation}
          onDismiss={() => setOperation(undefined)}
        />
      )}
    </div>
  );
}
