/**
 * Rust IPC 的唯一出入口：所有 command/event 都经此模块类型化封装，
 * 组件内禁止直接使用 invoke/listen（架构文档 §4）。
 */
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ArchivePlan, ArchiveHistoryEntry, ArchiveProgress } from "./types";
import type {
  CheckOutcome,
  DesktopItem,
  DesktopItemsChanged,
  FenceConfig,
  FenceRect,
  Layout,
  EverythingStatus,
  FileSearchRequest,
  FileSearchPage,
  SearchScope,
  SearchPreferences,
  RecentSearchInput,
  LauncherAppPatch,
  LauncherSnapshot,
  MonitorInfo,
  OrganizationPlan,
  OrganizationOutcome,
  Rule,
  Settings,
  SearchHotkeyStatus,
  UpdateInfo,
} from "./types";

// ---------- commands ----------

export const chooseArchiveFolder = () => invoke<string|null>("choose_archive_folder");
export const previewArchive = (root:string) => invoke<ArchivePlan>("preview_archive", {root});
export const executeArchive = (planId:string, excludedIds:string[]) => invoke<ArchiveHistoryEntry>("execute_archive", {planId, excludedIds});
export const archiveHistory = () => invoke<ArchiveHistoryEntry[]>("archive_history");
export const undoArchive = (operationId:string) => invoke<ArchiveHistoryEntry>("undo_archive", {operationId});
export const recoverArchive = (operationId:string) => invoke<ArchiveHistoryEntry>("recover_archive", {operationId});
export const onArchiveProgress = (callback:(progress:ArchiveProgress)=>void) => listen<ArchiveProgress>("physical-archive-progress",event=>callback(event.payload));

export const desktopTakeOver = () => invoke<void>("desktop_take_over");
export const desktopRestore = () => invoke<void>("desktop_restore");

export const listDesktopItems = () =>
  invoke<DesktopItem[]>("list_desktop_items");

export const getIcon = (id: string, size: number) =>
  invoke<string>("get_icon", { id, size });

export const launchItem = (id: string) => invoke<void>("launch_item", { id });

export const showContextMenu = (ids: string[], x: number, y: number) =>
  invoke<void>("show_context_menu", { ids, x, y });

/** 成功值是 PostRenameItem 确认的实际目标路径；取消/跳过/缺失回执均拒绝。 */
export const renameItem = (id: string, newName: string): Promise<string> =>
  invoke<string>("rename_item", { id, newName });

export const deleteItems = (ids: string[]) =>
  invoke<void>("delete_items", { ids });

export const beginDragOut = (ids: string[]) =>
  invoke<void>("begin_drag_out", { ids });

/** 外部文件移入桌面目录，返回预计的桌面新路径列表。 */
export const importFiles = (paths: string[]) =>
  invoke<string[]>("import_files", { paths });

/** 判断窗口内 (x,y) 处最上层可视窗口是否为外部窗口（OLE 拖出移交判定）。 */
export const foreignWindowAt = (x: number, y: number) =>
  invoke<boolean>("foreign_window_at", { x, y });

export const setInteractiveRegions = (rects: FenceRect[]) =>
  invoke<void>("set_interactive_regions", { rects });

export const getWindowMonitor = () =>
  invoke<MonitorInfo | null>("get_window_monitor");

export const listMonitors = () => invoke<MonitorInfo[]>("list_monitors");

export const loadSettings = () => invoke<Settings>("load_settings");
export const saveSettings = (settings: Settings) =>
  invoke<void>("save_settings", { settings });

export const loadRules = () => invoke<Rule[]>("load_rules");
export const saveRules = (rules: Rule[]) => invoke<void>("save_rules", { rules });
export const restoreDefaultRules = () =>
  invoke<Rule[]>("restore_default_rules");

/** 完成首次引导：保存设置/规则、自启、接管桌面、可选一键整理。 */
export const finishOnboarding = (
  settings: Settings,
  rules: Rule[] | null,
  arrange: boolean,
) => invoke<void>("finish_onboarding", { settings, rules, arrange });

export const loadLayout = () => invoke<Layout>("load_layout");

/** Logical grouping only: preview does not change files or layout. */
export const previewOrganization = () =>
  invoke<OrganizationPlan>("preview_organization");
export const applyOrganization = (planId: string, excludedIds: string[] = []) =>
  invoke<OrganizationOutcome>("apply_organization", { planId, excludedIds });
export const undoOrganization = (operationId: string) =>
  invoke<void>("undo_organization", { operationId });
export const saveLayout = (layout: Layout) =>
  invoke<void>("save_layout", { layout });

export const saveMonitorLayout = (
  fingerprint: string,
  monitor: { fences: FenceConfig[] },
  unassignedFenceId: string | null,
  retire?: string[],
) =>
  invoke<void>("save_monitor_layout", {
    fingerprint,
    monitor,
    unassignedFenceId,
    retire,
  });

export const setAutostart = (enable: boolean) =>
  invoke<void>("set_autostart", { enable });

export const openSettingsWindow = (section?: "general" | "desktop" | "search" | "gestures" | "appearance" | "about") => invoke<void>("open_settings", { section });
export const onSettingsSectionRequested = (cb: (section: string) => void) =>
  listen<string>("settings-section-requested", (e) => cb(e.payload));
export const openOnboardingWindow = () => invoke<void>("open_onboarding");

// ---------- 应用启动器 ----------
export const openSearchWindow = () => invoke<void>("open_search");
export const onSearchFocusRequested = (cb:()=>void) => listen("search-focus-requested",()=>cb());
export const getLauncherSnapshot = () =>
  invoke<LauncherSnapshot>("launcher_snapshot");
export const refreshLauncherApps = () =>
  invoke<LauncherSnapshot>("refresh_launcher_apps");
export const updateLauncherApp = (id: string, patch: LauncherAppPatch) =>
  invoke<LauncherSnapshot>("update_launcher_app", { id, patch });
export const launchLauncherApp = (id: string) =>
  invoke<void>("launch_launcher_app", { id });
export const getLauncherIcon = (id: string, size: number) =>
  invoke<string>("get_launcher_icon", { id, size });
export const pickLauncherApp = () =>
  invoke<LauncherSnapshot>("pick_launcher_app");
export const getSearchHotkey = () =>
  invoke<SearchHotkeyStatus>("get_search_hotkey");
export const setSearchHotkey = (shortcut: string) =>
  invoke<SearchHotkeyStatus>("set_search_hotkey", { shortcut });
export const onLauncherAppsChanged = (cb: (payload: LauncherSnapshot) => void) =>
  listen<LauncherSnapshot>("launcher-apps-changed", (e) => cb(e.payload));

// ---------- Everything 文件搜索（与应用目录独立） ----------
export const getEverythingStatus = () =>
  invoke<EverythingStatus>("get_everything_status");
export const refreshQuickSearch = () => invoke<void>("refresh_quick_search");
export const getSearchPreferences = () => invoke<SearchPreferences>("get_search_preferences");
export const setSearchScope = (scope: SearchScope) => invoke<SearchPreferences>("set_search_scope", {scope});
export const setSearchShortcuts = (shortcuts: import("./types").SearchShortcutBindings) => invoke<SearchPreferences>("set_search_shortcuts", {shortcuts});
export const rememberSearch = (entry: RecentSearchInput) => invoke<SearchPreferences>("remember_search", {entry});
export const removeRecentSearch = (id: string) => invoke<SearchPreferences>("remove_recent_search", {id});
export const clearRecentSearches = () => invoke<SearchPreferences>("clear_recent_searches");
export const onSearchPreferencesChanged = (cb: (payload: SearchPreferences) => void) =>
  listen<SearchPreferences>("search-preferences-changed", (e) => cb(e.payload));
export const searchEverything = (request: FileSearchRequest) =>
  invoke<FileSearchPage>("search_everything", { request });
export const openSearchFile = (id: string) =>
  invoke<void>("open_search_file", { id });
export const revealSearchFile = (id: string) =>
  invoke<void>("reveal_search_file", { id });
export const copySearchFilePath = (id: string) =>
  invoke<void>("copy_search_file_path", { id });
export const getSearchFileIcon = (id: string, size: number) =>
  invoke<string>("get_search_file_icon", { id, size });

// ---------- 检查更新（v1.1，需求 P1-4） ----------

export const getAppVersion = () => invoke<string>("get_app_version");

/** 手动检查更新（网络请求在 Rust 侧独立线程执行）。 */
export const checkUpdate = () => invoke<CheckOutcome>("check_update");

/** 用系统默认浏览器打开链接（仅 http/https）。 */
export const openUrl = (url: string) => invoke<void>("open_url", { url });

// ---------- events ----------

export const onDesktopItemsChanged = (
  cb: (payload: DesktopItemsChanged) => void,
): Promise<UnlistenFn> =>
  listen<DesktopItemsChanged>("desktop-items-changed", (e) => cb(e.payload));

export const onMonitorsChanged = (
  cb: (payload: MonitorInfo[]) => void,
): Promise<UnlistenFn> =>
  listen<MonitorInfo[]>("monitors-changed", (e) => cb(e.payload));

export const onSystemThemeChanged = (
  cb: (payload: { dark: boolean }) => void,
): Promise<UnlistenFn> =>
  listen<{ dark: boolean }>("system-theme-changed", (e) => cb(e.payload));

export const onTrayCommand = (
  cb: (payload: { action: string }) => void,
): Promise<UnlistenFn> =>
  listen<{ action: string }>("tray-command", (e) => cb(e.payload));

export const onSettingsChanged = (
  cb: (payload: Settings) => void,
): Promise<UnlistenFn> =>
  listen<Settings>("settings-changed", (e) => cb(e.payload));

export const onRulesChanged = (
  cb: (payload: Rule[]) => void,
): Promise<UnlistenFn> =>
  listen<Rule[]>("rules-changed", (e) => cb(e.payload));

/** v1.1 检查更新：后台静默检查发现新版本。 */
export const onUpdateAvailable = (
  cb: (payload: UpdateInfo) => void,
): Promise<UnlistenFn> =>
  listen<UpdateInfo>("update-available", (e) => cb(e.payload));

export interface FenceCreateDrag {
  phase: "start" | "move" | "end";
  x0: number;
  y0: number;
  x: number;
  y: number;
}

/** 桌面空白处右键拖拽画框（由 Rust 鼠标钩子转发，见架构 §3.3）。 */
export const onFenceCreateDrag = (
  cb: (payload: FenceCreateDrag) => void,
): Promise<UnlistenFn> =>
  listen<FenceCreateDrag>("fence-create-drag", (e) => cb(e.payload));
