import { useEffect, useRef } from "react";
import { useI18n } from "../i18n";
import { Icon } from "./Icon";

export function SelectionBar({
  count,
  allSelected,
  someSelected,
  disabled,
  onToggleAll,
  onInstall,
}: {
  count: number;
  allSelected: boolean;
  someSelected: boolean;
  disabled: boolean;
  onToggleAll: () => void;
  onInstall: () => void;
}) {
  const { t } = useI18n();
  const checkbox = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (checkbox.current)
      checkbox.current.indeterminate = someSelected && !allSelected;
  }, [someSelected, allSelected]);
  return (
    <div className="selection-bar">
      <label className="selection-all">
        <input
          type="checkbox"
          ref={checkbox}
          checked={allSelected}
          disabled={disabled}
          onChange={onToggleAll}
        />
        {t("selectAll")}
      </label>
      {count > 0 && (
        <span className="count-label">{t("selectedCount", { count })}</span>
      )}
      <button
        className="button primary compact"
        disabled={disabled || count === 0}
        onClick={onInstall}
      >
        <Icon name="download" size={16} />
        {t("installSelected")}
      </button>
    </div>
  );
}
