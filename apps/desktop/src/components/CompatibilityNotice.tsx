import type { CompatibilityWarning } from "../api";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";

export function CompatibilityNotice({
  warnings,
}: {
  warnings: CompatibilityWarning[];
}) {
  const { t } = useI18n();
  if (!warnings.length) return null;
  return (
    <div className="warning-panel operation-warnings" role="status">
      <div className="warning-title">
        <Icon name="warning" />
        <strong>{t("compatibility")}</strong>
      </div>
      {warnings.map((warning, index) => (
        <p key={`${warning.code}-${index}`}>
          {warning.code === "runtime-removed"
            ? t("runtimeUninstallHint")
            : warning.code === "runtime-requirement"
              ? t("runtimeRequirementWarning")
              : warning.message}
        </p>
      ))}
    </div>
  );
}
