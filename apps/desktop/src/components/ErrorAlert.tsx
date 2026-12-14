import { BackendError } from "../api";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";

export function isIntegrityError(error: unknown): boolean {
  return (
    error instanceof BackendError &&
    (/integrity|signature|hash/i.test(error.code) ||
      /signature|hash|签名|哈希/i.test(error.message))
  );
}
export function ErrorAlert({
  error,
  onClose,
}: {
  error: unknown;
  onClose?: () => void;
}) {
  const { t } = useI18n();
  const integrity = isIntegrityError(error);
  const message =
    error instanceof BackendError && error.code === "runtime-registry-not-ready"
      ? t("runtimeUnavailableHint")
      : error instanceof BackendError &&
          error.code === "runtime-version-not-found"
        ? t("runtimeVersionUnavailable")
        : error instanceof BackendError && error.code === "runtime-not-managed"
          ? t("runtimeUnmanaged")
          : error instanceof Error
            ? error.message
            : String(error);
  return (
    <div
      className={`error-alert ${integrity ? "integrity-error" : ""}`}
      role="alert"
    >
      <Icon name={integrity ? "shield" : "warning"} size={22} />
      <div>
        <strong>{integrity ? t("signatureFailure") : t("errorDetails")}</strong>
        <p>{integrity ? t("signatureFailureHint") : message}</p>
        {integrity && <code>{message}</code>}
      </div>
      {onClose && (
        <button
          className="icon-button"
          onClick={onClose}
          aria-label={t("dismiss")}
        >
          <Icon name="close" />
        </button>
      )}
    </div>
  );
}
