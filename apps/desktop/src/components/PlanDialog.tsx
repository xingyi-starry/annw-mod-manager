import { useEffect, useId, useRef, useState } from "react";
import type { InstallPlan, OperationResult, UninstallPlan } from "../api";
import { BackendError, formatBytes } from "../api";
import { useI18n } from "../i18n";
import { displayPath } from "../paths";
import { ErrorAlert } from "./ErrorAlert";
import { Icon } from "./Icon";

export type PlanRequest =
  | { kind: "install" | "update"; plan: InstallPlan }
  | { kind: "uninstall"; plan: UninstallPlan };
export function PlanDialog({
  request,
  onExecute,
  onDone,
  onCancel,
}: {
  request: PlanRequest;
  onExecute: (
    request: PlanRequest,
    backup: boolean,
  ) => Promise<OperationResult>;
  onDone: () => void;
  onCancel: () => void;
}) {
  const { t, language } = useI18n();
  const [backup, setBackup] = useState(false);
  const [acknowledged, setAcknowledged] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const titleId = useId();
  const dialogRef = useRef<HTMLDivElement>(null);
  const isInstall = request.kind !== "uninstall";
  const plan = request.plan;
  const warnings = plan.warnings;
  const mustAcknowledge = warnings.some(
    (warning) => warning.level === "incompatible",
  );
  const conflicts = isInstall ? (plan as InstallPlan).conflicts : [];
  const disabled =
    busy ||
    (mustAcknowledge && !acknowledged) ||
    (conflicts.length > 0 && !backup);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialogRef.current?.focus();
    const handler = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !busy) onCancel();
      if (event.key === "Tab") {
        const controls = dialogRef.current?.querySelectorAll<HTMLElement>(
          "button:not(:disabled), input:not(:disabled), a[href], select",
        );
        if (!controls?.length) return;
        const first = controls[0];
        const last = controls[controls.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first.focus();
        }
      }
    };
    document.addEventListener("keydown", handler);
    return () => {
      document.removeEventListener("keydown", handler);
      previous?.focus();
    };
  }, [busy, onCancel]);
  async function submit() {
    setBusy(true);
    setError(undefined);
    try {
      const result = await onExecute(request, backup);
      if (result.status !== "completed") {
        throw new BackendError(
          result.message,
          result.errorCode ?? `transaction-${result.status}`,
        );
      }
      onDone();
    } catch (cause) {
      setError(cause);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="modal-backdrop">
      <div
        className="plan-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        ref={dialogRef}
        tabIndex={-1}
      >
        <header className="dialog-header">
          <div className="dialog-header-icon">
            <Icon name={isInstall ? "download" : "trash"} size={23} />
          </div>
          <div>
            <h2 id={titleId}>
              {t(
                request.kind === "update"
                  ? "reviewUpdate"
                  : request.kind === "install"
                    ? "reviewInstall"
                    : "reviewUninstall",
              )}
            </h2>
            <p>
              <strong>
                {t("version")}: {plan.version}
              </strong>
            </p>
          </div>
          <button
            className="icon-button dialog-close"
            onClick={onCancel}
            disabled={busy}
            aria-label={t("close")}
          >
            <Icon name="close" />
          </button>
        </header>
        <div className="dialog-body">
          {isInstall && (
            <section className="plan-section">
              <div className="plan-section-heading">
                <h3>
                  {t("exactDownloads", {
                    count: (plan as InstallPlan).downloads.length,
                  })}
                </h3>
                <span>
                  {t("totalDownload")}:{" "}
                  <strong>
                    {formatBytes(
                      (plan as InstallPlan).downloads.reduce(
                        (sum, download) => sum + download.size,
                        0,
                      ),
                      language,
                    )}
                  </strong>
                </span>
              </div>
              <div className="download-list">
                {(plan as InstallPlan).downloads.map((download) => (
                  <div
                    className="download-row"
                    key={`${download.modId}-${download.version}`}
                  >
                    <Icon name="box" size={19} />
                    <div>
                      <strong>
                        {download.name} <span>v{download.version}</span>
                      </strong>
                      <small title={download.url}>{download.url}</small>
                      <code>SHA-256 {download.sha256}</code>
                    </div>
                    <span>{formatBytes(download.size, language)}</span>
                  </div>
                ))}
              </div>
            </section>
          )}
          {warnings.length > 0 && (
            <section className="warning-panel">
              <div className="warning-title">
                <Icon name="warning" />
                <h3>{t("compatibility")}</h3>
              </div>
              {warnings.map((warning) => (
                <div
                  className="warning-row"
                  key={`${warning.code}-${warning.message}`}
                >
                  <span className={`warning-level ${warning.level}`}>
                    {t(
                      warning.level === "incompatible"
                        ? "incompatible"
                        : "warning",
                    )}
                  </span>
                  <p>{warning.message}</p>
                </div>
              ))}
            </section>
          )}
          <section className="plan-section">
            <div className="plan-section-heading">
              <h3>{t("targetPaths")}</h3>
              <span>{plan.targetPaths.length}</span>
            </div>
            <div className="path-list">
              {plan.targetPaths.map((path) => (
                <code key={path}>
                  <Icon name="folder" size={14} />
                  {displayPath(path)}
                </code>
              ))}
            </div>
          </section>
          {conflicts.length > 0 && (
            <section className="conflict-panel">
              <div className="warning-title">
                <Icon name="warning" />
                <h3>{t("backupTitle")}</h3>
              </div>
              {conflicts.map((conflict) => (
                <div className="conflict-file" key={conflict.path}>
                  <code>{displayPath(conflict.path)}</code>
                  <span>
                    {conflict.reason === "different-hash"
                      ? t("fileHashMismatch")
                      : t("unmanagedFile")}
                  </span>
                  {conflict.expectedSha256 && (
                    <dl>
                      <div>
                        <dt>{t("expectedHash")}</dt>
                        <dd>{conflict.expectedSha256}</dd>
                      </div>
                      <div>
                        <dt>{t("actualHash")}</dt>
                        <dd>{conflict.actualSha256 ?? "—"}</dd>
                      </div>
                    </dl>
                  )}
                </div>
              ))}
              <label className="check-label">
                <input
                  type="checkbox"
                  checked={backup}
                  onChange={(event) => setBackup(event.target.checked)}
                />
                <span>
                  <strong>{t("backupOverwrite")}</strong>
                </span>
              </label>
            </section>
          )}
          {mustAcknowledge && (
            <label className="check-label acknowledgement">
              <input
                type="checkbox"
                checked={acknowledged}
                onChange={(event) => setAcknowledged(event.target.checked)}
              />
              <span>
                <strong>{t("acknowledgement")}</strong>
                <small>{t("continueIncompatible")}</small>
              </span>
            </label>
          )}
          {error ? <ErrorAlert error={error} /> : null}
        </div>
        <footer className="dialog-footer">
          <button className="button ghost" onClick={onCancel} disabled={busy}>
            {t("cancel")}
          </button>
          <button
            className={`button ${request.kind === "uninstall" ? "danger" : "primary"}`}
            onClick={() => void submit()}
            disabled={disabled}
          >
            {busy ? (
              <span className="spinner" />
            ) : (
              <Icon name={isInstall ? "download" : "trash"} />
            )}{" "}
            {busy
              ? t("working")
              : t(
                  request.kind === "update"
                    ? "confirmUpdate"
                    : request.kind === "install"
                      ? "confirmInstall"
                      : "confirmUninstall",
                )}
          </button>
        </footer>
      </div>
    </div>
  );
}
