import type { OperationProgress } from "../api";
import { BackendError } from "../api";
import { useI18n } from "../i18n";
import { isIntegrityError } from "./ErrorAlert";
import { Icon } from "./Icon";

export function OperationToast({
  operation,
  onDismiss,
}: {
  operation: OperationProgress;
  onDismiss: () => void;
}) {
  const { t } = useI18n();
  const percent = operation.total
    ? Math.min(100, Math.round((operation.completed / operation.total) * 100))
    : operation.status === "running"
      ? 15
      : 100;
  const integrity =
    (operation.status === "failed" || operation.status === "rolled-back") &&
    isIntegrityError(
      new BackendError(operation.message ?? "", operation.errorCode),
    );
  const statusText = {
    running: t("running"),
    completed: t("completed"),
    failed: t("failed"),
    "rolled-back": t("rolledBack"),
  }[operation.status];
  return (
    <aside
      className={`operation-toast ${operation.status}`}
      aria-live="polite"
      aria-label={t("operationProgress")}
    >
      <div className="operation-top">
        <span className="operation-icon">
          <Icon
            name={
              operation.status === "completed"
                ? "check"
                : integrity
                  ? "shield"
                  : operation.status === "running"
                    ? "refresh"
                    : "warning"
            }
            className={operation.status === "running" ? "spin" : ""}
          />
        </span>
        <div>
          <strong>{integrity ? t("signatureFailure") : statusText}</strong>
          {(operation.status === "failed" ||
            operation.status === "rolled-back") &&
            operation.message && <small>{operation.message}</small>}
          {integrity && <small>{t("signatureFailureHint")}</small>}
        </div>
        <button
          className="icon-button"
          onClick={onDismiss}
          aria-label={t("dismiss")}
        >
          <Icon name="close" size={16} />
        </button>
      </div>
      <div
        className="progress-track"
        role="progressbar"
        aria-valuenow={percent}
        aria-valuemin={0}
        aria-valuemax={100}
      >
        <span style={{ width: `${percent}%` }} />
      </div>
      <div className="operation-bottom">
        <span>
          {operation.currentFile ??
            {
              install: t("install"),
              update: t("update"),
              uninstall: t("uninstall"),
              verify: t("verifyAll"),
            }[operation.kind]}
        </span>
        <span>{percent}%</span>
      </div>
    </aside>
  );
}
