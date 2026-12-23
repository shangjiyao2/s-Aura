import { useState } from "react";
import { Segmented } from "antd";
import { useTranslation } from "react-i18next";
import type { Settings } from "@/ipc/types";

export function FencePreview({ settings, dark, opacity }: { settings: Settings; dark: boolean; opacity: number }) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<"icons" | "details">("icons");
  const iconSize = settings.iconSize === "small" ? 32 : settings.iconSize === "large" ? 64 : 48;
  const names = [t("settings.previewDocument"), t("settings.previewFolder")];
  return <div className="fence-display-preview">
    <div className="preview-mode-row"><strong>{t("settings.displayPreview")}</strong><Segmented disabled={false} value={mode} onChange={(value) => setMode(value as typeof mode)} options={[{ value: "icons", label: t("settings.previewIcons") }, { value: "details", label: t("settings.previewDetails") }]} /></div>
    <div className="preview-wallpaper">
      <div className="preview-fence" style={{ color: dark ? "#f2f4f7" : "#172025", background: dark ? `rgba(16,16,20,${opacity})` : `rgba(250,250,252,${opacity})` }}>
        <div className="preview-fence-title">{t("settings.desktopIconsSection")}<span aria-hidden="true">···</span></div>
        <div className={"preview-fence-items " + mode}>
          {names.map((name, index) => <div className="preview-file" key={name}>
            <svg aria-hidden="true" width={mode === "icons" ? iconSize : 24} height={mode === "icons" ? iconSize : 24} viewBox="0 0 32 32" fill="none" stroke="currentColor" strokeWidth="1.6">
              {index === 1 ? <path d="M3 10V7h10l3 4h13v17H3V10Z" /> : <><path d="M7 3h12l7 7v19H7V3Z" /><path d="M19 3v8h7M11 16h11M11 21h8" /></>}
            </svg>
            <span className="preview-file-name" title={name}>{name}</span>
            {mode === "details" && <small>{index === 1 ? t("categories.folders") : "PDF · 128 KB"}</small>}
          </div>)}
        </div>
      </div>
    </div>
    <p className="card-description">{t("settings.displayPreviewHint", { size: iconSize, opacity: Math.round(opacity * 100) })}</p>
  </div>;
}
