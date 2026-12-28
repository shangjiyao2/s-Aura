import React, { useEffect, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import {
  Button,
  Checkbox,
  ConfigProvider,
  Input,
  Segmented,
  Select,
  Slider,
  Switch,
  Table,
  message,
  theme as antdTheme,
} from "antd";
import { useTranslation } from "react-i18next";
import "@/i18n";
import i18n, { detectSystemLang } from "@/i18n";
import {
  checkUpdate,
  getAppVersion,
  loadRules,
  loadSettings,
  onUpdateAvailable,
  openUrl,
  restoreDefaultRules,
  saveRules,
  saveSettings,
  clearRecentSearches,
  getEverythingStatus,
  getLauncherSnapshot,
  getSearchHotkey,
  getSearchPreferences,
  onLauncherAppsChanged,
  onSettingsChanged,
  onSearchPreferencesChanged,
  onSettingsSectionRequested,
  onRulesChanged,
  openSearchWindow,
  pickLauncherApp,
  refreshLauncherApps,
  setSearchHotkey,
  setSearchShortcuts,
  setSearchScope,
  updateLauncherApp,
} from "@/ipc";
import type { CheckOutcome, EverythingStatus, LauncherSnapshot, Rule, SearchHotkeyStatus, SearchPreferences, Settings } from "@/ipc/types";
import { DEFAULT_SETTINGS } from "@/stores/settingsStore";
import { resolveFenceTitle } from "@/rules/engine";
import { applyTheme, isDarkTheme, THEME_PRESETS, themeTokens } from "@/theme/presets";
import "./settings.css";
import {ShortcutInput} from "./ShortcutInput";
import {DEFAULT_SEARCH_SHORTCUTS, SEARCH_SHORTCUT_IDS} from "../search/searchShortcuts";
import type {SearchShortcutBindings, SearchShortcutId} from "@/ipc/types";
import { OrganizationWorkspace } from "./OrganizationWorkspace";
import { PhysicalArchiveWorkspace } from "./PhysicalArchiveWorkspace";
import { FencePreview } from "./FencePreview";
import { filterSettingsEntries, SETTINGS_SEARCH_DEFINITIONS, type SettingsSearchEntry } from "./settingsSearch";
import { isSettingsTab, settingsNavigationIndex, settingsNavigationMode, type SettingsTab } from "./settingsNavigation";

type DesktopTab = "behavior" | "rules" | "appearance";
type IconName =
  | "sliders"
  | "rules"
  | "palette"
  | "info"
  | "plus"
  | "refresh"
  | "check"
  | "alert"
  | "layers"
  | "grid"
  | "dock"
  | "sparkle"
  | "download";

const desktopHost = isTauri();

function Icon({ name }: { name: IconName }) {
  const paths: Record<IconName, React.ReactNode> = {
    sliders: <><path d="M4 7h16M4 17h16" /><circle cx="9" cy="7" r="2" /><circle cx="15" cy="17" r="2" /></>,
    rules: <><path d="M5 6h14M5 12h14M5 18h14" /><circle cx="8" cy="6" r="1.5" /><circle cx="15" cy="12" r="1.5" /><circle cx="10" cy="18" r="1.5" /></>,
    palette: <><path d="M12 3a9 9 0 1 0 0 18h1.2a2.2 2.2 0 0 0 0-4.4h-.7a1.8 1.8 0 0 1 0-3.6H16a5 5 0 0 0 5-5c0-2.8-4-5-9-5Z" /><circle cx="7.8" cy="10" r=".8" /><circle cx="10.5" cy="6.7" r=".8" /><circle cx="15" cy="7" r=".8" /></>,
    info: <><circle cx="12" cy="12" r="9" /><path d="M12 11v5M12 8h.01" /></>,
    plus: <path d="M12 5v14M5 12h14" />,
    refresh: <><path d="M20 7v5h-5M4 17v-5h5" /><path d="M6.5 6a8 8 0 0 1 13 6M17.5 18a8 8 0 0 1-13-6" /></>,
    check: <path d="m5 12 4.5 4.5L19 7" />,
    alert: <><path d="M12 4 3.5 19h17L12 4Z" /><path d="M12 9v4M12 16.5h.01" /></>,
    layers: <><path d="m12 3 9 5-9 5-9-5 9-5Z" /><path d="m3 13 9 5 9-5" /></>,
    grid: <><rect x="4" y="4" width="6" height="6" rx="1.2" /><rect x="14" y="4" width="6" height="6" rx="1.2" /><rect x="4" y="14" width="6" height="6" rx="1.2" /><rect x="14" y="14" width="6" height="6" rx="1.2" /></>,
    dock: <><rect x="3" y="5" width="18" height="14" rx="2.5" /><path d="M15 5v14M17.5 9h.01M17.5 12h.01M17.5 15h.01" /></>,
    sparkle: <><path d="M12 3.5 14 9l5.5 2-5.5 2-2 5.5L10 13l-5.5-2L10 9l2-5.5Z" /><path d="m19 3 .7 2.3L22 6l-2.3.7L19 9l-.7-2.3L16 6l2.3-.7L19 3Z" /></>,
    download: <><path d="M12 4v11m0 0 4-4m-4 4-4-4" /><path d="M5 19h14" /></>,
  };
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{paths[name]}</svg>;
}

function SettingRow({
  label,
  hint,
  control,
  stacked = false,
  searchId,
}: {
  label: React.ReactNode;
  hint?: React.ReactNode;
  control: React.ReactNode;
  stacked?: boolean;
  searchId?: string;
}) {
  return (
    <div id={searchId ? "setting-" + searchId : undefined} tabIndex={searchId ? -1 : undefined} className={"setting-row" + (stacked ? " is-stacked" : "")}>
      <div className="setting-copy">
        <span className="setting-label">{label}</span>
        {hint && <span className="setting-hint">{hint}</span>}
      </div>
      <div className="setting-control">{control}</div>
    </div>
  );
}

function SettingsCard({
  title,
  icon,
  children,
  className = "",
  searchId,
  summary,
}: {
  title?: React.ReactNode;
  icon?: IconName;
  children: React.ReactNode;
  className?: string;
  searchId?: string;
  summary?: string;
}) {
  const heading = <>{icon && <span className="card-icon"><Icon name={icon} /></span>}{title}</>;
  if (summary) return <details id={searchId ? "setting-" + searchId : undefined} tabIndex={searchId ? -1 : undefined} className={"settings-card settings-fold " + className}>
    <summary className="card-heading"><span>{heading}</span><small>{summary}</small></summary>
    <div className="card-body">{children}</div>
  </details>;
  return (
    <section id={searchId ? "setting-" + searchId : undefined} tabIndex={searchId ? -1 : undefined} className={"settings-card " + className}>
      {title && (
        <div className="card-heading">
          {icon && <span className="card-icon"><Icon name={icon} /></span>}
          {title}
        </div>
      )}
      <div className="card-body">{children}</div>
    </section>
  );
}

/** 统一设置中心：总体设置 / 桌面整理 / 搜索 / 外观 / 关于。 */
function SettingsApp() {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [rules, setRules] = useState<Rule[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [active, setActive] = useState<SettingsTab>(() => {
    const section = new URLSearchParams(window.location.search).get("section");
    return isSettingsTab(section) ? section : "general";
  });
  const [desktopTab, setDesktopTab] = useState<DesktopTab>("behavior");
  const [settingsQuery, setSettingsQuery] = useState("");
  const [settingsLookupOpen, setSettingsLookupOpen] = useState(false);
  const [settingTarget, setSettingTarget] = useState<string | null>(null);
  const settingsSearchRef = useRef<HTMLInputElement>(null);
  const settingsResultsRef = useRef<HTMLDivElement>(null);
  const settingsNavRef = useRef<HTMLElement>(null);
  const settingsContentRef = useRef<HTMLDivElement>(null);
  const settingsToggleRef = useRef<HTMLButtonElement>(null);
  const settingsHeadingRef = useRef<HTMLHeadingElement>(null);
  const [navigationMode, setNavigationMode] = useState(() => settingsNavigationMode(window.innerWidth));
  const [paneOpen, setPaneOpen] = useState(() => window.innerWidth >= 860);
  const [saving, setSaving] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [searchBusy, setSearchBusy] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [hotkey, setHotkey] = useState<SearchHotkeyStatus | null>(null);
  const [hotkeyDraft, setHotkeyDraft] = useState("");
  const [shortcutsDraft,setShortcutsDraft]=useState<SearchShortcutBindings>(DEFAULT_SEARCH_SHORTCUTS);
  const [searchPreferences, setSearchPreferences] = useState<SearchPreferences | null>(null);
  const [catalog, setCatalog] = useState<LauncherSnapshot | null>(null);
  const [everything, setEverything] = useState<EverythingStatus | null>(null);
  const [opacityDraft, setOpacityDraft] = useState<number | null>(null);
  const settingsRef = useRef(settings);
  const mutation = useRef(false);
  const searchMutation = useRef(false);
  const mounted = useRef(true);
  const [systemDark, setSystemDark] = useState(() =>
    typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches,
  );
  // v1.1 检查更新（需求 P1-4）
  const [appVersion, setAppVersion] = useState("");
  const [checking, setChecking] = useState(false);
  const [outcome, setOutcome] = useState<CheckOutcome | null>(null);
  const [hasUpdate, setHasUpdate] = useState(false);

  const dark = isDarkTheme(settings, systemDark);
  const currentTheme = settings.themePreset === "system" && settings.themeMode !== "system" ? settings.themeMode : settings.themePreset;

  useEffect(() => {
    mounted.current = true;
    if (!desktopHost) {
      setLoaded(true);
      return () => { mounted.current = false; };
    }
    const unlisteners: (() => void)[] = [];
    const register = (promise: Promise<() => void>) => {
      void promise.then((unlisten) => mounted.current ? unlisteners.push(unlisten) : unlisten()).catch(() => {});
    };
    register(onSettingsChanged((next) => {
      if (!mounted.current) return;
      settingsRef.current = next;
      setSettings(next);
      if (next.searchEnabled) void getSearchHotkey().then((status) => { if (mounted.current) setHotkey(status); }).catch(() => {});
    }));
    register(onRulesChanged((next) => { if (mounted.current) setRules(next); }));
    register(onSearchPreferencesChanged((next) => { if (mounted.current) setSearchPreferences(next); }));
    register(onSettingsSectionRequested((section) => { if (mounted.current && isSettingsTab(section)) setActive(section); }));
    register(onLauncherAppsChanged((next) => { if (mounted.current) setCatalog(next); }));
    register(onUpdateAvailable(() => { if (mounted.current) setHasUpdate(true); }));
    Promise.all([loadSettings(), loadRules()]).then(([s, r]) => {
      if (!mounted.current) return;
      settingsRef.current = s;
      setSettings(s);
      setRules(r);
      setLoaded(true);
    }).catch((error) => { if (mounted.current) setLoadError(String(error)); });
    getAppVersion().then((version) => { if (mounted.current) setAppVersion(version); }).catch(() => {});
    return () => { mounted.current = false; unlisteners.forEach((unlisten) => unlisten()); };
  }, []);

  useEffect(() => {
    void i18n.changeLanguage(settings.language === "system" ? detectSystemLang() : settings.language);
  }, [settings.language]);

  useEffect(() => {
    if (!desktopHost || active !== "search") return;
    let cancelled = false;
    setSearchError(null);
    const requests = [
      getSearchHotkey().then((next) => { if (!cancelled) { setHotkey(next); setHotkeyDraft(next.shortcut); } }),
      getSearchPreferences().then((next) => { if (!cancelled) {setSearchPreferences(next);setShortcutsDraft(next.shortcuts??DEFAULT_SEARCH_SHORTCUTS);} }),
      getLauncherSnapshot().then((next) => { if (!cancelled) setCatalog(next); }),
      getEverythingStatus().then((next) => { if (!cancelled) setEverything(next); }),
    ];
    void Promise.allSettled(requests).then((results) => {
      const errors = results.filter((result): result is PromiseRejectedResult => result.status === "rejected");
      if (!cancelled && errors.length) setSearchError(errors.map((result) => String(result.reason)).join("；"));
    });
    return () => { cancelled = true; };
  }, [active, settings.searchEnabled]);

  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const media = matchMedia("(prefers-color-scheme: dark)");
    const sync = () => setSystemDark(media.matches);
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, []);

  useEffect(() => {
    applyTheme(settings, systemDark);
  }, [settings.themePreset, settings.themeMode, settings.reducedMotion, systemDark]);

  useEffect(() => {
    let previous = settingsNavigationMode(window.innerWidth);
    const resize = () => {
      const next = settingsNavigationMode(window.innerWidth);
      if (previous === next) return;
      previous = next;
      setNavigationMode(next);
      setPaneOpen(next === "expanded");
    };
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (document.querySelector('.ant-modal-wrap:not([style*="display: none"]), [role="dialog"]')) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        settingsSearchRef.current?.focus();
        settingsSearchRef.current?.select();
      } else if (event.key === "F6") {
        event.preventDefault();
        const focused = document.activeElement;
        const current = settingsNavRef.current?.contains(focused) ? 1
          : settingsContentRef.current?.contains(focused) ? 2 : 0;
        const next = (current + (event.shiftKey ? 2 : 1)) % 3;
        if (next === 0) settingsSearchRef.current?.focus();
        else if (next === 1) {
          if (settingsNavigationMode(window.innerWidth) === "minimal") setPaneOpen(true);
          requestAnimationFrame(() => settingsNavRef.current?.querySelector<HTMLButtonElement>('[aria-current="page"]')?.focus());
        } else {
          if (settingsNavigationMode(window.innerWidth) === "minimal") setPaneOpen(false);
          settingsContentRef.current?.focus();
        }
      } else if (event.key === "Escape" && paneOpen && navigationMode !== "expanded") {
        event.preventDefault();
        setPaneOpen(false);
        settingsToggleRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigationMode, paneOpen]);

  useEffect(() => {
    if (!settingTarget || !loaded) return;
    const frame = requestAnimationFrame(() => {
      const target = document.getElementById("setting-" + settingTarget);
      if (!target) return;
      const fold = target.closest("details");
      if (fold) fold.open = true;
      target.scrollIntoView({ block: "center" });
      target.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [settingTarget, active, desktopTab, loaded]);

  const update = async (patch: Partial<Settings>) => {
    if (!desktopHost || mutation.current || searchMutation.current) return;
    mutation.current = true;
    setSaving(true);
    const next = { ...settingsRef.current, ...patch };
    try {
      await saveSettings(next);
      const saved = await loadSettings();
      if (mounted.current) { settingsRef.current = saved; setSettings(saved); }
    } catch (e) {
      message.error(String(e));
    } finally {
      mutation.current = false;
      if (mounted.current) { setSaving(false); setOpacityDraft(null); }
    }
  };

  const updateRules = async (next: Rule[]) => {
    if (!desktopHost || mutation.current || searchMutation.current) return false;
    mutation.current = true;
    setSaving(true);
    try {
      await saveRules(next);
      if (mounted.current) setRules(next);
      return true;
    } catch (e) {
      message.error(String(e));
      return false;
    } finally {
      mutation.current = false;
      if (mounted.current) setSaving(false);
    }
  };

  const changeAutoArrange = async (autoArrange: boolean) => {
    await update({ autoArrange });
  };

  const runSearchAction = async (action: () => Promise<void>) => {
    if (!desktopHost || searchMutation.current || mutation.current || !settingsRef.current.searchEnabled) return;
    searchMutation.current = true;
    setSearchBusy(true);
    setSearchError(null);
    try {
      await action();
    } catch (error) {
      if (mounted.current) setSearchError(String(error));
    } finally {
      searchMutation.current = false;
      if (mounted.current) setSearchBusy(false);
    }
  };

  if (!loaded) return <div className="settings-loading" role={loadError ? "alert" : "status"}>{loadError || t("settings.loading")}</div>;

  const enabledText = (value: boolean) => t(value ? "settings.enabledValue" : "settings.disabledValue");
  const savedValues: Record<string, string> = {
    language: settings.language === "system" ? t("settings.followSystem") : settings.language === "zh-CN" ? "简体中文" : "English",
    autostart: enabledText(settings.autostart), desktopEnabled: enabledText(settings.desktopEnabled),
    searchEnabled: enabledText(settings.searchEnabled), autoArrange: enabledText(settings.autoArrange),
    manageSystemIcons: enabledText(settings.manageSystemIcons), rules: rules.map((rule) => resolveFenceTitle(rule.targetFence) + " " + rule.exts.join(" " )).join(" "),
    style: t(settings.style === "solid" ? "settings.styleSolid" : "settings.styleAcrylic"),
    opacity: Math.round(settings.opacity * 100) + "%", iconSize: t("settings.icon" + settings.iconSize[0].toUpperCase() + settings.iconSize.slice(1)),
    snapGrid: enabledText(settings.snapGrid), edgeDock: enabledText(settings.edgeDock),
    dockStyle: t(settings.dockStyle === "slide" ? "settings.dockStyleSlide" : "settings.dockStyleDrawer"),
    theme: t("settings.theme" + currentTheme[0].toUpperCase() + currentTheme.slice(1)),
    reducedMotion: enabledText(settings.reducedMotion), searchShortcut: hotkey?.shortcut ?? "",
    searchScope: t(searchPreferences?.scope === "all" ? "settings.searchFullDisk" : "settings.searchQuick"),
    autoCheckUpdate: enabledText(settings.autoCheckUpdate), updateSource: settings.updateUrl,
  };
  const settingEntries: SettingsSearchEntry[] = SETTINGS_SEARCH_DEFINITIONS.map((entry) => ({
    ...entry, label: t(entry.labelKey), hint: entry.hintKey ? t(entry.hintKey) : "", current: savedValues[entry.id] ?? "",
  }));
  const settingMatches = filterSettingsEntries(settingEntries, settingsQuery);
  const locateSetting = (entry: SettingsSearchEntry) => {
    setSettingTarget(null);
    setActive(entry.section);
    if (entry.desktopSection) setDesktopTab(entry.desktopSection);
    setSettingsQuery("");
    if (navigationMode === "minimal") setPaneOpen(false);
    requestAnimationFrame(() => setSettingTarget(entry.id));
  };
  const changePage = (tab: SettingsTab) => {
    setSettingTarget(null);
    setActive(tab);
    setSettingsLookupOpen(false);
    if (navigationMode === "minimal" || paneOpen && navigationMode === "compact") {
      setPaneOpen(false);
      requestAnimationFrame(() => settingsHeadingRef.current?.focus());
    }
  };
  const navigateButtons = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
    const index = buttons.indexOf(event.target as HTMLButtonElement);
    if (index < 0) return;
    const next = settingsNavigationIndex(index, buttons.length, event.key);
    if (next === null) return;
    event.preventDefault();
    buttons[next]?.focus();
  };

  const general = (
    <div className="settings-stack settings-grid">
      <SettingsCard title={t("settings.basicsSection")} icon="sliders">
        <SettingRow
          searchId="language"
          label={t("settings.language")}
          hint={t("settings.languageHint")}
          control={
            <Select
              value={settings.language}
              onChange={(v) => update({ language: v })}
              options={[
                { value: "system", label: t("settings.followSystem") },
                { value: "zh-CN", label: "简体中文" },
                { value: "en-US", label: "English" },
              ]}
            />
          }
        />
        <SettingRow
          searchId="autostart"
          label={t("settings.autostart")}
          hint={t("settings.autostartHint")}
          control={
            <Switch
              checked={settings.autostart}
              onChange={(v) => update({ autostart: v })}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title={t("settings.featuresSection")} icon="layers">
        <SettingRow
          searchId="desktopEnabled"
          label={t("settings.desktop")}
          hint={t("settings.desktopEnabledHint")}
          control={<Switch aria-label={t("settings.desktopEnabled")} checked={settings.desktopEnabled} loading={saving} onChange={(desktopEnabled) => update({ desktopEnabled })} />}
        />
        <SettingRow
          searchId="searchEnabled"
          label={t("settings.search")}
          hint={t("settings.searchEnabledHint")}
          control={<Switch aria-label={t("settings.searchEnabled")} checked={settings.searchEnabled} loading={saving} onChange={(searchEnabled) => update({ searchEnabled })} />}
        />
      </SettingsCard>
    </div>
  );

  const desktopBehavior = (
    <div className="settings-stack">
      <SettingsCard title={t("settings.arrangementSection")} icon="layers">
        <SettingRow
          searchId="autoArrange"
          label={t("settings.autoArrange")}
          hint={t("settings.autoArrangeHint")}
          control={
            <Switch
              aria-label={t("settings.autoArrange")}
              checked={settings.autoArrange}
              loading={saving}
              onChange={changeAutoArrange}
            />
          }
        />
        <SettingRow
          searchId="manageSystemIcons"
          label={t("settings.manageSystemIcons")}
          hint={t("settings.manageSystemIconsHint")}
          control={
            <Switch
              checked={settings.manageSystemIcons}
              onChange={(v) => update({ manageSystemIcons: v })}
            />
          }
        />
      </SettingsCard>
    </div>
  );

  const ruleColumns = [
    {
      title: t("settings.targetFence"),
      render: (r: Rule) => (
        <Checkbox
          checked={r.enabled}
          onChange={(e) =>
            updateRules(
              rules.map((x) =>
                x.id === r.id ? { ...x, enabled: e.target.checked } : x,
              ),
            )
          }
        >
          <span className="rule-fence">{resolveFenceTitle(r.targetFence)}</span>
        </Checkbox>
      ),
    },
    {
      title: t("settings.extensions"),
      render: (r: Rule) =>
        r.matchFolders ? (
          <span className="rule-badge">{t("categories.folders")}</span>
        ) : (
          <Input
            size="small"
            defaultValue={r.exts.join(", ")}
            placeholder="txt, png, pdf"
            onBlur={async (e) => {
              const input = e.currentTarget;
              const saved = await updateRules(
                rules.map((x) =>
                  x.id === r.id
                    ? {
                        ...x,
                        exts: e.target.value
                          .split(/[,，\s]+/)
                          .map((s) => s.trim().toLowerCase().replace(/^\./, ""))
                          .filter(Boolean),
                      }
                    : x,
                ),
              );
              if (!saved) input.value = r.exts.join(", ");
            }}
          />
        ),
    },
    {
      title: "",
      width: 52,
      render: (r: Rule) => (
        <Button
          size="small"
          danger
          type="text"
          aria-label={t("settings.deleteRule")}
          onClick={() => updateRules(rules.filter((x) => x.id !== r.id))}
        >
          ✕
        </Button>
      ),
    },
  ];

  const rulesTab = (
    <div className="settings-stack">
      <div className="rules-note">
        <Icon name="layers" />
        <span>{t("settings.rulesHint")}</span>
      </div>
      <SettingsCard className="rules-card" searchId="rules">
        <Table
          rowKey="id"
          size="small"
          pagination={false}
          columns={ruleColumns}
          dataSource={rules}
          locale={{
            emptyText: <div className="rules-empty">{t("settings.rulesEmpty")}</div>,
          }}
        />
      </SettingsCard>
      <div className="rules-actions">
        <Button
          type="primary"
          icon={<Icon name="plus" />}
          onClick={() =>
            updateRules([
              ...rules,
              {
                id: crypto.randomUUID(),
                name: "custom",
                exts: [],
                matchFolders: false,
                targetFence: t("fence.newFenceDefaultName"),
                enabled: true,
              },
            ])
          }
        >
          {t("settings.addRule")}
        </Button>
        <Button
          icon={<Icon name="refresh" />}
          onClick={async () => {
            if (!desktopHost || mutation.current || searchMutation.current) return;
            mutation.current = true;
            setSaving(true);
            try {
              const next = await restoreDefaultRules();
              if (mounted.current) setRules(next);
            } catch (e) {
              message.error(String(e));
            } finally {
              mutation.current = false;
              if (mounted.current) setSaving(false);
            }
          }}
        >
          {t("settings.restoreDefaultRules")}
        </Button>
      </div>
    </div>
  );

  const desktopAppearance = (
    <div className="settings-stack settings-grid">
      <SettingsCard title={t("settings.fencesIconsSection")} icon="palette">
        <FencePreview settings={settings} dark={dark} opacity={opacityDraft ?? settings.opacity} />
        <SettingRow
          searchId="style"
          label={t("settings.style")}
          hint={t("settings.styleHint")}
          control={
            <Segmented
              value={settings.style}
              onChange={(value) => update({ style: value as Settings["style"] })}
              options={[
                { value: "acrylic", label: t("settings.styleAcrylic") },
                { value: "solid", label: t("settings.styleSolid") },
              ]}
            />
          }
        />
        <SettingRow
          searchId="opacity"
          label={t("settings.opacity")}
          hint={t("settings.opacityHint")}
          control={
            <div className="slider-field">
              <Slider
                min={0.2}
                max={0.8}
                step={0.02}
                value={opacityDraft ?? settings.opacity}
                onChange={setOpacityDraft}
                onChangeComplete={(v) => update({ opacity: v })}
                tooltip={{ formatter: (v) => `${Math.round((v ?? 0) * 100)}%` }}
              />
              <span className="slider-value">{Math.round((opacityDraft ?? settings.opacity) * 100)}%</span>
            </div>
          }
        />
      </SettingsCard>

      <SettingsCard title={t("settings.desktopIconsSection")} icon="grid">
        <SettingRow
          searchId="iconSize"
          label={t("settings.iconSize")}
          hint={t("settings.iconSizeHint")}
          control={
            <Segmented
              value={settings.iconSize}
              onChange={(value) => update({ iconSize: value as Settings["iconSize"] })}
              options={[
                { value: "small", label: t("settings.iconSmall") },
                { value: "medium", label: t("settings.iconMedium") },
                { value: "large", label: t("settings.iconLarge") },
              ]}
            />
          }
        />
        <SettingRow
          searchId="snapGrid"
          label={t("settings.snapGrid")}
          hint={t("settings.snapGridHint")}
          control={
            <Switch
              checked={settings.snapGrid}
              onChange={(v) => update({ snapGrid: v })}
            />
          }
        />
      </SettingsCard>

      <SettingsCard title={t("settings.dockSection")} icon="dock" summary={settings.edgeDock ? savedValues.dockStyle : enabledText(false)}>
        <SettingRow
          searchId="edgeDock"
          label={t("settings.edgeDock")}
          hint={t("settings.edgeDockHint")}
          control={
            <Switch
              checked={settings.edgeDock}
              onChange={(v) => update({ edgeDock: v })}
            />
          }
        />
        <SettingRow
          searchId="dockStyle"
          label={t("settings.dockStyle")}
          control={
            <Segmented
              disabled={!settings.edgeDock || !settings.desktopEnabled || !desktopHost || saving}
              value={settings.dockStyle}
              onChange={(value) => update({ dockStyle: value as Settings["dockStyle"] })}
              options={[
                { value: "slide", label: t("settings.dockStyleSlide") },
                { value: "drawer", label: t("settings.dockStyleDrawer") },
              ]}
            />
          }
        />
      </SettingsCard>

    </div>
  );

  const appearance = (
    <div className="settings-stack">
      <SettingsCard title={t("settings.themesSection")} icon="palette" className="theme-card" searchId="theme">
        <p className="card-description">{t("settings.themesHint")}</p>
        <div className="theme-options" role="group" aria-label={t("settings.themesSection")}>
          {THEME_PRESETS.filter((preset) => preset.id !== "system").map((preset) => {
            const preview = themeTokens(preset.id, preset.id === "dark" || preset.id === "black");
            const selected = currentTheme === preset.id;
            return <button key={preset.id} type="button" className={"theme-option" + (selected ? " is-selected" : "")} aria-pressed={selected} disabled={!desktopHost || saving || searchBusy} onClick={() => update({ themePreset: preset.id, themeMode: preset.id === "dark" || preset.id === "black" ? "dark" : "light" })}>
              <span className={"theme-preview theme-preview-" + preset.id} style={{ background: preview.surface, borderColor: preview.line }} aria-hidden="true">
                <span className="preview-sidebar" style={{ background: preview.sidebar, borderColor: preview.line }}><i style={{ background: preview.accent }} /><i style={{ background: preview.line }} /><i style={{ background: preview.line }} /></span>
                <span className="preview-content"><i style={{ background: preview.accent }} /><span style={{ background: preview.panel, borderColor: preview.line }}><i style={{ background: preview.line }} /><i style={{ background: preview.line }} /></span></span>
              </span>
              <span className="theme-option-label">{t(preset.labelKey)}{selected && <Icon name="check" />}</span>
            </button>;
          })}
        </div>
        <SettingRow label={t("settings.themeSystem")} hint={t("settings.themeModeHint")} control={<Switch aria-label={t("settings.themeSystem")} checked={settings.themePreset === "system" && settings.themeMode === "system"} onChange={(enabled) => update(enabled ? { themePreset: "system", themeMode: "system" } : { themePreset: dark ? "dark" : "light", themeMode: dark ? "dark" : "light" })} />} />
      </SettingsCard>
      <SettingsCard title={t("settings.motionSection")} icon="sparkle">
        <SettingRow
          searchId="reducedMotion"
          label={t("settings.reducedMotion")}
          hint={t("settings.reducedMotionHint")}
          control={
            <Switch
              checked={settings.reducedMotion}
              onChange={(v) => update({ reducedMotion: v })}
            />
          }
        />
      </SettingsCard>
    </div>
  );

  const featureNote = (enabled: boolean) => !enabled && <div className="feature-note" role="status"><Icon name="info" /><span>{t("settings.featureDisabledHint")}</span><button type="button" onClick={() => setActive("general")}>{t("settings.goToGeneral")}</button></div>;

  const desktop = <div className="settings-stack desktop-settings">
    {featureNote(settings.desktopEnabled)}
    <nav className="settings-subnav" aria-label={t("settings.desktop")} onKeyDown={navigateButtons}>
      {(["behavior", "rules", "appearance"] as DesktopTab[]).map((tab) => <button key={tab} type="button" aria-pressed={desktopTab === tab} className={desktopTab === tab ? "is-active" : ""} onClick={() => setDesktopTab(tab)}>{t(tab === "behavior" ? "settings.arrangementSection" : tab === "rules" ? "settings.rules" : "settings.desktopAppearance")}</button>)}
    </nav>
    <ConfigProvider componentDisabled={!desktopHost || saving || !settings.desktopEnabled}>
      {desktopTab === "behavior" ? desktopBehavior : desktopTab === "rules" ? rulesTab : desktopAppearance}
    </ConfigProvider>
  </div>;

  const savedShortcuts=searchPreferences?.shortcuts??DEFAULT_SEARCH_SHORTCUTS;
  const search = <div className="settings-stack search-settings">
    {featureNote(settings.searchEnabled)}
    {searchError && <div className="feature-note is-error" role="alert"><Icon name="alert" /><span>{searchError}</span></div>}
    <ConfigProvider componentDisabled={!desktopHost || saving || searchBusy || !settings.searchEnabled}>
      <div className="settings-grid">
        <SettingsCard title={t("settings.searchShortcutSection")} icon="sliders" searchId="searchShortcut">
          <p className="card-description">{t("settings.searchShortcutHint")}</p>
          <form className="shortcut-form" onSubmit={(event) => {
            event.preventDefault();
            void runSearchAction(async () => {
              const next = await setSearchHotkey(hotkeyDraft.trim());
              if (mounted.current) { setHotkey(next); setHotkeyDraft(next.shortcut); }
            });
          }}>
            <label htmlFor="search-shortcut">{t("settings.searchShortcut")}</label>
            <div><ShortcutInput id="search-shortcut" value={hotkeyDraft} disabled={!hotkey || !desktopHost || saving || searchBusy || !settings.searchEnabled} english={i18n.language.startsWith("en")} onChange={setHotkeyDraft} onInvalid={()=>setSearchError(t("settings.shortcutInvalid"))} /><Button htmlType="submit" type="primary" disabled={!desktopHost || saving || searchBusy || !settings.searchEnabled || !hotkey || !hotkeyDraft.trim() || hotkeyDraft.trim() === hotkey.shortcut}>{t("settings.save")}</Button></div>
          </form>
          <div className={"search-status" + (hotkey?.error ? " is-error" : "")} role="status"><Icon name={hotkey?.registered ? "check" : "info"} /><span>{!settings.searchEnabled ? t("settings.searchStopped") : hotkey ? hotkey.error || t(hotkey.registered ? "settings.shortcutRegistered" : "settings.shortcutUnavailable") : t("settings.loading")}</span></div>
          <div className="card-actions"><Button onClick={() => void runSearchAction(async () => { await openSearchWindow(); })}>{t("settings.openSearch")}</Button></div>
          <details className="shortcuts-help"><summary>{t("settings.searchKeyboardHelp")}</summary><dl>
            <div><dt><kbd>{savedShortcuts.focus} / {savedShortcuts.focusAlternate}</kbd></dt><dd>{t("settings.searchKeyFocus")}</dd></div>
            <div><dt><kbd>{[savedShortcuts.home,savedShortcuts.all,savedShortcuts.apps,savedShortcuts.folder,savedShortcuts.file].join(" / ")}</kbd></dt><dd>{t("settings.searchKeyViews")}</dd></div>
            <div><dt><kbd>{savedShortcuts.scope}</kbd></dt><dd>{t("settings.searchKeyScope")}</dd></div>
            <div><dt><kbd>{savedShortcuts.previous} / {savedShortcuts.next}</kbd></dt><dd>{t("settings.searchKeyPage")}</dd></div>
            <div><dt><kbd>{savedShortcuts.reveal}</kbd></dt><dd>{t("settings.searchKeyReveal")}</dd></div>
            <div><dt><kbd>{savedShortcuts.refresh}</kbd></dt><dd>{t("settings.searchKeyRefresh")}</dd></div>
          </dl></details>
        </SettingsCard>
        <SettingsCard title={t("settings.searchKeyboardHelp")} icon="sliders" searchId="searchKeyboardHelp" summary={t("settings.shortcutRecordHint")}>
          <p className="card-description">{t("settings.shortcutRecordHint")}</p>
          <form className="local-shortcuts-form" onSubmit={event=>{
            event.preventDefault();
            void runSearchAction(async()=>{const next=await setSearchShortcuts(shortcutsDraft);if(mounted.current){setSearchPreferences(next);setShortcutsDraft(next.shortcuts??DEFAULT_SEARCH_SHORTCUTS);}});
          }}>
            {SEARCH_SHORTCUT_IDS.map((id:SearchShortcutId)=><div className="local-shortcut-row" key={id}>
              <label htmlFor={"shortcut-"+id}>{t("settings.shortcutActions."+id)}</label>
              <ShortcutInput id={"shortcut-"+id} value={shortcutsDraft[id]} disabled={!searchPreferences||!desktopHost||saving||searchBusy||!settings.searchEnabled} english={i18n.language.startsWith("en")} onChange={value=>setShortcutsDraft(current=>({...current,[id]:value}))} onInvalid={()=>setSearchError(t("settings.shortcutInvalid"))}/>
            </div>)}
            <div className="card-actions"><Button htmlType="button" onClick={()=>setShortcutsDraft({...DEFAULT_SEARCH_SHORTCUTS})}>{t("settings.shortcutDefaults")}</Button><Button htmlType="submit" type="primary" disabled={!searchPreferences||SEARCH_SHORTCUT_IDS.every(id=>shortcutsDraft[id]===(searchPreferences.shortcuts??DEFAULT_SEARCH_SHORTCUTS)[id])}>{t("settings.save")}</Button></div>
          </form>
        </SettingsCard>
        <SettingsCard title={t("settings.searchScopeSection")} icon="layers" searchId="searchScope">
          <SettingRow stacked label={t("settings.searchDefaultScope")} hint={t("settings.searchScopeHint")} control={<Segmented value={searchPreferences?.scope} disabled={!searchPreferences || !desktopHost || saving || searchBusy || !settings.searchEnabled} options={[{ value: "quick", label: t("settings.searchQuick") }, { value: "all", label: t("settings.searchFullDisk") }]} onChange={(value) => void runSearchAction(async () => { const next = await setSearchScope(value as SearchPreferences["scope"]); if (mounted.current) setSearchPreferences(next); })} />} />
          <SettingRow label="Everything" hint={everything ? everything.error || (everything.available ? t("settings.everythingConnected") + (everything.version ? ` · ${everything.version}` : "") : t("settings.everythingUnavailable")) : t("settings.loading")} control={<Button onClick={() => void runSearchAction(async () => { const next = await getEverythingStatus(); if (mounted.current) setEverything(next); })}>{t("settings.refresh")}</Button>} />
        </SettingsCard>
        <SettingsCard title={t("settings.searchHistorySection")} icon="rules" searchId="searchHistory">
          <SettingRow label={t("settings.searchHistory")} hint={t("settings.searchHistoryHint", { count: searchPreferences?.history.length ?? 0 })} control={<Button disabled={!desktopHost || saving || searchBusy || !settings.searchEnabled || !searchPreferences?.history.length} onClick={() => void runSearchAction(async () => { const next = await clearRecentSearches(); if (mounted.current) setSearchPreferences(next); })}>{t("settings.clearHistory")}</Button>} />
        </SettingsCard>
        <SettingsCard title={t("settings.searchAppsSection")} icon="grid" searchId="searchApps" summary={t("settings.searchAppsHint")}>
          <p className="card-description">{t("settings.searchAppsHint")}</p>
          <div className="card-actions">
            <Button icon={<Icon name="plus" />} onClick={() => void runSearchAction(async () => { const next = await pickLauncherApp(); if (mounted.current) setCatalog(next); })}>{t("settings.addSearchApp")}</Button>
            <Button icon={<Icon name="refresh" />} onClick={() => void runSearchAction(async () => { const next = await refreshLauncherApps(); if (mounted.current) setCatalog(next); })}>{t("settings.refreshApps")}</Button>
          </div>
          {catalog?.error && <p className="search-status is-error" role="alert">{catalog.error}</p>}
          <div className="hidden-apps-heading">{t("settings.hiddenApps")}<span>{catalog?.apps.filter((app) => app.hidden).length ?? "—"}</span></div>
          <div className="settings-hidden-apps">
            {catalog?.apps.some((app) => app.hidden) ? catalog.apps.filter((app) => app.hidden).map((app) => <div className="settings-hidden-app" key={app.id}><span title={app.location}>{app.name}</span><Button size="small" onClick={() => void runSearchAction(async () => { const next = await updateLauncherApp(app.id, { hidden: false }); if (mounted.current) setCatalog(next); })}>{t("settings.restoreApp")}</Button></div>) : <p className="card-description">{catalog ? t("settings.noHiddenApps") : t("settings.loading")}</p>}
          </div>
        </SettingsCard>
      </div>
    </ConfigProvider>
  </div>;

  // v1.1 检查更新（需求 P1-4）：手动检查 + 结果状态 + 忽略此版本
  const doCheck = async () => {
    setChecking(true);
    try {
      const r = await checkUpdate();
      setOutcome(r);
      if (r.status === "updateAvailable") setHasUpdate(true);
    } catch (e) {
      message.error(String(e));
    } finally {
      setChecking(false);
    }
  };

  const updateStatusLine = () => {
    if (!outcome) return null;
    switch (outcome.status) {
      case "upToDate":
        return (
          <div className="update-status is-ok">
            <Icon name="check" />
            <span>{t("settings.upToDate")}</span>
          </div>
        );
      case "unconfigured":
        return (
          <div className="update-status is-muted">
            <Icon name="info" />
            <span>{t("settings.updateUnconfigured")}</span>
          </div>
        );
      case "failed":
        return (
          <div className="update-status is-error">
            <Icon name="alert" />
            <span>
              {t("settings.updateFailed")}
              {outcome.error ? `: ${outcome.error}` : ""}
            </span>
          </div>
        );
      case "updateAvailable":
      case "ignored": {
        const info = outcome.info;
        if (!info) return null;
        const en = i18n.language.startsWith("en");
        const notes = en && info.notesEn ? info.notesEn : info.notes;
        return (
          <div className="update-result">
            <div className="update-result-heading">
              <span className="update-badge"><Icon name="download" /></span>
              <strong>{t("settings.updateAvailable")} · v{info.version}</strong>
            </div>
            {notes && <p className="update-notes">{notes}</p>}
            <div className="update-result-actions">
              {info.url && (
                <Button type="primary" size="small" onClick={() => openUrl(info.url)}>
                  {t("settings.download")}
                </Button>
              )}
              {settings.ignoredUpdateVersion !== info.version ? (
                <Button
                  size="small"
                  onClick={() => {
                    update({ ignoredUpdateVersion: info.version });
                    message.success(t("settings.versionIgnored"));
                  }}
                >
                  {t("settings.ignoreVersion")}
                </Button>
              ) : (
                <span className="update-ignored">{t("settings.versionIgnored")}</span>
              )}
            </div>
          </div>
        );
      }
      default:
        return null;
    }
  };

  const about = (
    <div className="settings-stack">
      <div className="about-hero">
        <div className="about-mark">✦</div>
        <div className="about-copy">
          <div className="about-title-row">
            <h2>s-Aura</h2>
            <span className="about-version">v{appVersion || "…"}</span>
          </div>
          <p className="about-tagline">{t("settings.aboutTagline")}</p>
        </div>
      </div>

      <SettingsCard title={t("settings.updateSection")} icon="refresh" searchId="updateCheck">
        <div className="update-check-row">
          <div className="setting-copy">
            <span className="setting-label">
              {t("settings.version")} · {appVersion || "…"}
            </span>
            <span className="setting-hint">{t("settings.updateCheckHint")}</span>
          </div>
          <Button
            type={hasUpdate ? "primary" : "default"}
            loading={checking}
            icon={<Icon name="refresh" />}
            onClick={doCheck}
          >
            {checking ? t("settings.checking") : t("settings.checkUpdate")}
          </Button>
        </div>
        {updateStatusLine()}
        <SettingRow
          searchId="autoCheckUpdate"
          label={t("settings.autoCheckUpdate")}
          control={
            <Switch
              checked={settings.autoCheckUpdate}
              onChange={(v) => update({ autoCheckUpdate: v })}
            />
          }
        />
        <SettingRow
          stacked
          searchId="updateSource"
          label={t("settings.updateSource")}
          hint={t("settings.updateSourceHint")}
          control={
            <Input
              className="update-source-input"
              placeholder={t("settings.updateSourcePlaceholder")}
              defaultValue={settings.updateUrl}
              onBlur={(e) => {
                const v = e.target.value.trim();
                if (v !== settings.updateUrl) update({ updateUrl: v });
              }}
            />
          }
        />
      </SettingsCard>

      <p className="config-note">{t("settings.configNote")}</p>
    </div>
  );

  const navItems: { key: SettingsTab; icon: IconName; label: string; hint: string }[] = [
    {
      key: "general",
      icon: "sliders",
      label: t("settings.general"),
      hint: t("settings.generalHint"),
    },
    {
      key: "desktop",
      icon: "layers",
      label: t("settings.desktop"),
      hint: t("settings.desktopHint"),
    },
    {
      key: "search",
      icon: "sliders",
      label: t("settings.search"),
      hint: t("settings.searchHint"),
    },
    {
      key: "appearance",
      icon: "palette",
      label: t("settings.appearance"),
      hint: t("settings.appearanceHint"),
    },
    {
      key: "about",
      icon: "info",
      label: t("settings.about"),
      hint: t("settings.aboutHint"),
    },
  ];
  const current = navItems.find((item) => item.key === active) ?? navItems[0];
  const content =
    active === "general" ? general
      : active === "desktop" ? desktop
        : active === "search" ? search
          : active === "appearance" ? appearance
            : about;

  const palette = themeTokens(settings.themePreset, dark);

  return (
    <ConfigProvider
      componentDisabled={!desktopHost || saving || searchBusy}
      theme={{
        algorithm: dark ? antdTheme.darkAlgorithm : antdTheme.defaultAlgorithm,
        token: {
          colorPrimary: palette.accentSolid,
          colorInfo: palette.accentSolid,
          colorBgContainer: palette.panel,
          colorBgElevated: palette.panel,
          colorBorder: palette.border,
          colorBorderSecondary: palette.line,
          colorText: palette.text,
          colorTextSecondary: palette.muted,
          colorTextTertiary: palette.muted,
          borderRadius: 6,
          controlHeight: 32,
          fontSize: 13,
          fontFamily:
            '"Segoe UI Variable", "Segoe UI", "Microsoft YaHei UI", sans-serif',
        },
        components: {
          Button: { primaryShadow: "none", defaultShadow: "none" },
          Table: { headerBg: "transparent", rowHoverBg: "transparent" },
        },
      }}
    >
      <div className="settings-shell" data-navigation={navigationMode} data-pane-open={paneOpen}>
        <div className="settings-titlebar">
          <button ref={settingsToggleRef} type="button" className="settings-pane-toggle" aria-label={t(paneOpen ? "settings.closeNavigation" : "settings.navigation")} aria-controls="settings-sidebar" aria-expanded={paneOpen} onClick={() => setPaneOpen((open) => !open)}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden="true"><path d="M5 7h14M5 12h14M5 17h14" /></svg>
          </button>
          <span className="settings-window-title"><span aria-hidden="true">✦</span>{t("settings.title")}</span>
          <div className="settings-search-host" onFocusCapture={() => setSettingsLookupOpen(true)} onBlurCapture={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setSettingsLookupOpen(false); }}>
            <div className="settings-search-bar" role="search" aria-label={t("settings.findSetting")}>
              <label className="settings-visually-hidden" htmlFor="settings-search">{t("settings.findSetting")}</label>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><circle cx="10.5" cy="10.5" r="6.5" /><path d="m16 16 4 4" /></svg>
              <input ref={settingsSearchRef} id="settings-search" value={settingsQuery} placeholder={t("settings.findSettingPlaceholder")} onChange={(event) => setSettingsQuery(event.target.value)} onKeyDown={(event) => {
                if (event.key === "Escape") { event.preventDefault(); setSettingsQuery(""); }
                if (event.key === "ArrowDown" && settingMatches.length) { event.preventDefault(); settingsResultsRef.current?.querySelector<HTMLButtonElement>("button")?.focus(); }
                if (event.key === "Enter" && settingMatches[0]) { event.preventDefault(); locateSetting(settingMatches[0]); }
              }} aria-controls={settingsQuery.trim() && settingsLookupOpen ? "settings-search-results" : undefined} />
              {settingsQuery && <button type="button" onClick={() => { setSettingsQuery(""); settingsSearchRef.current?.focus(); }}>{t("settings.clearSettingSearch")}</button>}
            </div>
            {settingsQuery.trim() && settingsLookupOpen && <div ref={settingsResultsRef} id="settings-search-results" className="settings-search-results" role="region" aria-label={t("settings.findSetting")} onKeyDown={(event) => {
              const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
              const index = buttons.indexOf(event.target as HTMLButtonElement);
              if (event.key === "Escape") { event.preventDefault(); setSettingsQuery(""); settingsSearchRef.current?.focus(); }
              else if (event.key === "ArrowUp" && index === 0) { event.preventDefault(); settingsSearchRef.current?.focus(); }
              else if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
                event.preventDefault();
                const next = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1 : Math.max(0, Math.min(buttons.length - 1, index + (event.key === "ArrowDown" ? 1 : -1)));
                buttons[next]?.focus();
              }
            }}>
              <p role="status">{t("settings.settingSearchCount", { count: settingMatches.length })}</p>
              {settingMatches.length === 0 && <p>{t("settings.settingSearchEmpty")}</p>}
              {settingMatches.map((entry) => <button key={entry.id} type="button" onClick={() => locateSetting(entry)}>
                <strong>{entry.label}</strong><span>{t("settings." + entry.section)}{entry.desktopSection && " › " + t(entry.desktopSection === "behavior" ? "settings.arrangementSection" : entry.desktopSection === "rules" ? "settings.rules" : "settings.desktopAppearance")}</span>
                {entry.current && <small>{t("settings.currentValue")}: {entry.current}</small>}
              </button>)}
            </div>}
          </div>
        </div>
        <div className="settings-body">
        {(navigationMode === "minimal" || navigationMode === "compact") && paneOpen && <button type="button" className="settings-pane-backdrop" tabIndex={-1} aria-label={t("settings.closeNavigation")} onClick={() => { setPaneOpen(false); settingsToggleRef.current?.focus(); }} />}
        <aside id="settings-sidebar" className="settings-sidebar" hidden={navigationMode === "minimal" && !paneOpen}>
          <div className="settings-brand">
            <span className="settings-brand-mark">✦</span>
            <div>
              <strong>s-Aura</strong>
              <span>{t("settings.title")}</span>
            </div>
          </div>
          <nav ref={settingsNavRef} className="settings-nav" aria-label={t("settings.title")} onKeyDown={navigateButtons}>
            {navItems.map((item) => (
              <button
                key={item.key}
                type="button"
                className={active === item.key ? "is-active" : ""}
                aria-current={active === item.key ? "page" : undefined}
                aria-label={item.label}
                title={item.label}
                onClick={() => changePage(item.key)}
              >
                <Icon name={item.icon} />
                <span>{item.label}</span>
                {item.key === "about" && hasUpdate && <span className="nav-dot" aria-hidden="true" />}
              </button>
            ))}
          </nav>
          <div className="settings-sidebar-footer">
            <span className="version-chip">v{appVersion || "…"}</span>
            <span>Windows 10 / 11</span>
          </div>
        </aside>

        <main className="settings-main">
          <header className="settings-header">
            <div className="settings-breadcrumb" aria-label={t("settings.title")}>{t("settings.title")}<span aria-hidden="true">›</span>{current.label}</div>
            <h1 ref={settingsHeadingRef} tabIndex={-1}>{current.label}</h1>
            <p>{current.hint}</p>
            <span className="settings-save-status" role="status">{!desktopHost ? t("settings.browserPreview") : saving || searchBusy ? t("settings.saving") : t("settings.autoSaveHint")}</span>
          </header>
          <div ref={settingsContentRef} className="settings-scroll" tabIndex={-1} aria-label={current.label}>
            <div className="settings-page" key={active}>
              {content}
            </div>
            <div className="settings-page organization-page" hidden={active !== "desktop" || desktopTab !== "behavior"}>
              <OrganizationWorkspace disabled={!desktopHost || saving || !settings.desktopEnabled} revision={JSON.stringify([rules, settings.autoArrange, settings.desktopEnabled, settings.manageSystemIcons])} />
              <PhysicalArchiveWorkspace disabled={!desktopHost || saving} />
            </div>
          </div>
        </main>
        </div>
      </div>
    </ConfigProvider>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <SettingsApp />
  </React.StrictMode>,
);
