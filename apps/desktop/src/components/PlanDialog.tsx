import { useEffect, useId, useRef, useState } from "react";
import type { InstallPlan, OperationResult, UninstallPlan } from "../api";
import { BackendError } from "../api";
import { useI18n } from "../i18n";
import { displayPath } from "../paths";
import { ErrorAlert } from "./ErrorAlert";
import { Icon } from "./Icon";
import { CompatibilityNotice } from "./CompatibilityNotice";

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
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>();
  const titleId = useId();
  const dialogRef = useRef<HTMLDivElement>(null);
  const isInstall = request.kind !== "uninstall";
  const plan = request.plan;
  const conflicts = isInstall ? (plan as InstallPlan).conflicts : [];
  const disabled = busy;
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
      const result = await onExecute(request, conflicts.length > 0);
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
              {t(isInstall ? "backupTitle" : "reviewUninstall")}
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
          <CompatibilityNotice warnings={plan.warnings} />
          {!isInstall && (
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
          )}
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
                </div>
              ))}
            </section>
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
                  isInstall
                    ? conflicts.length
                      ? "backupOverwrite"
                      : "install"
                    : "confirmUninstall",
                )}
          </button>
        </footer>
      </div>
    </div>
  );
}
