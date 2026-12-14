import { useCallback, useEffect, useState } from "react";
import type {
  BootstrapData,
  InstallPlan,
  OperationProgress,
  OperationResult,
  Settings as SettingsModel,
  UninstallPlan,
} from "./api";
import {
  bootstrap,
  installMod,
  onOperationProgress,
  planInstall,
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
  const [operation, setOperation] = useState<OperationProgress>();
  const [verifying, setVerifying] = useState(false);

  const load = useCallback(async () => {
    setLoading(true);
    setError(undefined);
    try {
      const result = await bootstrap();
      setData({ ...result, settings: { ...result.settings, language } });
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
    setRefreshing(true);
    await withErrors(async () => {
      const result = await refreshRegistry();
      setData((current) => (current ? { ...current, ...result } : current));
      setNotice(t("metadataDone"));
    });
    setRefreshing(false);
  }
  async function chooseRoot(root: string) {
    await withErrors(async () => {
      const result = await selectGameRoot(root);
      setData({ ...result, settings: { ...result.settings, language } });
    });
  }
  async function prepareInstall(modId: string, version: string) {
    setPlanning(true);
    await withErrors(async () => {
      const next = await planInstall(modId, version);
      setPlan({
        kind: data?.installed.some((item) => item.id === modId)
          ? "update"
          : "install",
        plan: next,
      });
    });
    setPlanning(false);
  }
  async function prepareUninstall(modId: string) {
    setPlanning(true);
    await withErrors(async () => {
      const next: UninstallPlan = await planUninstall(modId);
      setPlan({ kind: "uninstall", plan: next });
    });
    setPlanning(false);
  }
  async function execute(
    request: PlanRequest,
    backup: boolean,
  ): Promise<OperationResult> {
    const installPlanValue: InstallPlan | undefined =
      request.kind !== "uninstall" ? request.plan : undefined;
    if (installPlanValue) return installMod(installPlanValue, backup);
    return uninstallMod(request.plan as UninstallPlan);
  }
  async function completeOperation() {
    const completed = plan;
    setPlan(undefined);
    if (completed) {
      const modId = completed.plan.modId;
      setNotice(
        completed.kind === "uninstall"
          ? t("uninstallSuccess", {
              name:
                data?.installed.find((item) => item.id === modId)?.name ??
                modId,
            })
          : t(
              completed.kind === "update" ? "updateSuccess" : "installSuccess",
              {
                name:
                  data?.mods.find((item) => item.id === modId)?.name ?? modId,
                version: completed.plan.version,
              },
            ),
      );
    }
    await withErrors(async () => {
      const fresh = await bootstrap();
      setData({ ...fresh, settings: { ...fresh.settings, language } });
    });
  }
  async function verify() {
    setVerifying(true);
    await withErrors(async () => {
      const installed = await verifyInstallation();
      setData((current) => (current ? { ...current, installed } : current));
      setNotice(t("verificationDone"));
    });
    setVerifying(false);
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
                {tab === "browse" && (
                  <Browse
                    mods={data.mods}
                    installed={data.installed}
                    game={data.game}
                    onRefresh={() => void refresh()}
                    refreshing={refreshing}
                    onPlan={(id, version) => void prepareInstall(id, version)}
                  />
                )}{" "}
                {tab === "installed" && (
                  <Installed
                    installed={data.installed}
                    game={data.game}
                    busy={verifying}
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
      {planning && (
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
          onCancel={() => setPlan(undefined)}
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
