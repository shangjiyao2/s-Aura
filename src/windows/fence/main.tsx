import React, { useEffect, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import "@/i18n";
import "@/theme/global.css";
import "./fence.css";
import i18n from "@/i18n";
import {
  desktopRestore,
  desktopTakeOver,
  getWindowMonitor,
  loadRules,
  loadSettings,
  onDesktopItemsChanged,
  onRulesChanged,
  onSettingsChanged,
  onTrayCommand,
  openSettingsWindow,
  setInteractiveRegions,
} from "@/ipc";
import type { Rule, Settings } from "@/ipc/types";
import { DEFAULT_SETTINGS } from "@/stores/settingsStore";
import { useIconStore } from "@/stores/iconStore";
import { useLayoutStore } from "@/stores/layoutStore";
import { useUiStore } from "@/stores/uiStore";
import { FenceCanvas } from "./FenceCanvas";
import { applyTheme } from "@/theme/presets";

const ICON_SIZES = { small: 32, medium: 48, large: 64 } as const;

/** 按设置应用主题/风格/图标尺寸（UI 规范 2.x）。 */
function applySettings(s: Settings) {
  const root = document.documentElement;
  applyTheme(s);
  root.dataset.style = s.style;
  root.dataset.reducedMotion = String(s.reducedMotion);
  const size = ICON_SIZES[s.iconSize] ?? 48;
  root.style.setProperty("--icon-size", `${size}px`);
  root.style.setProperty("--cell-w", `${size + 28}px`);
  root.style.setProperty("--fence-opacity", String(s.opacity));
  root.style.setProperty(
    "--fence-opacity-solid",
    String(Math.min(s.opacity + 0.13, 0.95)),
  );
  if (s.language !== "system") i18n.changeLanguage(s.language);
  useLayoutStore.setState({ snapGrid: s.snapGrid });
}

function FenceWindow() {
  const ready = useLayoutStore((s) => s.ready);
  const [iconSize, setIconSize] = useState(48);
  const [bootstrapError, setBootstrapError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [manualDesktop, setManualDesktop] = useState(false);
  const [desktopEnabled, setDesktopEnabled] = useState(true);
  const manualPanel = useRef<HTMLDivElement>(null);
  const restoredDesktop = useRef(false);

  useEffect(() => {
    if (!manualDesktop) return;
    const updateRegions = () => {
      const rect = manualPanel.current?.getBoundingClientRect();
      void setInteractiveRegions(rect
        ? [{ x: rect.x, y: rect.y, w: rect.width, h: rect.height }]
        : []).catch(() => undefined);
    };
    updateRegions();
    window.addEventListener("resize", updateRegions);
    return () => window.removeEventListener("resize", updateRegions);
  }, [manualDesktop]);

  useEffect(() => {
    let disposed = false;
    let autoArrange = true;
    const unlisteners: (() => void)[] = [];
    const cleanup = () => unlisteners.splice(0).forEach((unlisten) => unlisten());
    const subscribe = async (listen: () => Promise<() => void>) => {
      if (disposed) return;
      const unlisten = await listen();
      if (disposed) unlisten();
      else unlisteners.push(unlisten);
    };
    const reportLayoutError = (error: unknown) => {
      if (disposed) return;
      console.error("fence layout update failed", error);
      useUiStore.getState().showToast({ msg: "布局更新失败: " + String(error) });
    };
    setBootstrapError(null);
    (async () => {
      const settings = await loadSettings().catch(() => DEFAULT_SETTINGS);
      if (disposed) return;
      applySettings(settings);
      setDesktopEnabled(settings.desktopEnabled !== false);
      setIconSize(ICON_SIZES[settings.iconSize] ?? 48);
      autoArrange = settings.autoArrange !== false;
      if (settings.desktopEnabled === false) {
        await desktopRestore();
        await setInteractiveRegions([]);
        if (disposed) return;
        restoredDesktop.current = true;
        await subscribe(() => onSettingsChanged((next) => {
          if (!disposed && next.desktopEnabled !== false) setAttempt((value) => value + 1);
        }));
        return;
      }
      if (!autoArrange) {
        // 回退层没有自由桌面渲染；保留系统图标，禁止初始化或写入栅栏归属。
        await desktopRestore();
        if (disposed) return;
        restoredDesktop.current = true;
        setManualDesktop(true);
        await setInteractiveRegions([]);
        await subscribe(() => onSettingsChanged((next) => {
          if (!disposed && (next.desktopEnabled === false || next.autoArrange !== false)) {
            setAttempt((value) => value + 1);
          }
        }));
        return;
      }

      // 显示器/规则读取失败不能伪装成 dev 主屏或空规则，必须停止并允许重试。
      const monitor = await getWindowMonitor();
      let rules: Rule[] = await loadRules();
      const items = await useIconStore.getState().load();
      if (disposed) return;
      await useLayoutStore.getState().init(monitor, items, rules);
      if (disposed) return;
      if (restoredDesktop.current) {
        await desktopTakeOver();
        if (disposed) return;
        restoredDesktop.current = false;
      }
      setManualDesktop(false);

      await subscribe(() => onDesktopItemsChanged((change) => {
        if (disposed || !autoArrange) return;
        const { removedIds } = useIconStore.getState().applyChange(change);
        void useLayoutStore.getState().externalRenames(change.renamed)
          .then(() => useLayoutStore.getState().handleItemsChanged(removedIds, rules)).catch(reportLayoutError);
      }));

      await subscribe(() => onRulesChanged((next) => {
        if (disposed || !autoArrange) return;
        rules = next;
        void useLayoutStore.getState().handleItemsChanged([], rules).catch(reportLayoutError);
      }));

      await subscribe(() => onSettingsChanged(async (s) => {
        if (disposed) return;
        try {
          if (s.desktopEnabled === false) {
            autoArrange = false;
            setDesktopEnabled(false);
            await desktopRestore();
            await setInteractiveRegions([]);
            restoredDesktop.current = true;
            setAttempt((value) => value + 1);
            return;
          }
          if (s.autoArrange === false) {
            autoArrange = false;
            await desktopRestore();
            if (disposed) return;
            restoredDesktop.current = true;
            setManualDesktop(true);
            await setInteractiveRegions([]);
            return;
          }
          if (!autoArrange) {
            setAttempt((value) => value + 1);
            return;
          }
          applySettings(s);
          setIconSize(ICON_SIZES[s.iconSize] ?? 48);
          const prevIds = Object.keys(useIconStore.getState().items);
          const list = await useIconStore.getState().load();
          if (disposed || !autoArrange) return;
          const nextIds = new Set(list.map((i) => i.id));
          const removed = prevIds.filter((id) => !nextIds.has(id));
          await useLayoutStore.getState().handleItemsChanged(removed, rules);
        } catch (error) {
          reportLayoutError(error);
        }
      }));

      await subscribe(() => onTrayCommand(({ action }) => {
        if (disposed || !autoArrange) return;
        if (action === "arrange" && useLayoutStore.getState().isPrimary) {
          const all = Object.values(useIconStore.getState().items);
          void useLayoutStore.getState().arrangeAll(all, rules).catch(reportLayoutError);
        }
      }));
    })().catch((error) => {
      cleanup();
      if (disposed) return;
      console.error("fence bootstrap failed", error);
      setBootstrapError(String(error));
      if (!autoArrange) {
        setManualDesktop(true);
        void setInteractiveRegions([]).catch(() => undefined);
        return;
      }
      // 画布尚未挂载时也让错误提示/重试按钮可点击，不写任何布局配置。
      void setInteractiveRegions([
        { x: 0, y: 0, w: window.innerWidth, h: window.innerHeight },
      ]).catch(() => undefined);
    });
    return () => {
      disposed = true;
      cleanup();
    };
  }, [attempt]);

  if (!desktopEnabled) return null;
  if (bootstrapError) {
    return (
      <div className="toast" role="alert" ref={manualPanel}>
        <span>栅栏初始化失败: {bootstrapError}</span>
        <button type="button" onClick={() => setAttempt((value) => value + 1)}>重试</button>
      </div>
    );
  }
  if (manualDesktop) {
    return (
      <div className="toast" role="alert" ref={manualPanel}>
        <span>手动桌面模式需要原生渲染引擎，已恢复系统桌面</span>
        <button type="button" onClick={() => {
          void openSettingsWindow().catch((error) => console.error("open settings failed", error));
        }}>打开设置</button>
      </div>
    );
  }
  if (!ready) return null;
  return <FenceCanvas iconSize={iconSize} />;
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <FenceWindow />
  </React.StrictMode>,
);
