import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import ReactDOM from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  getLauncherSnapshot, refreshLauncherApps, updateLauncherApp, launchLauncherApp,
  getSearchHotkey, pickLauncherApp, onLauncherAppsChanged, openSettingsWindow,
  loadSettings, onSettingsChanged, openSearchFile, revealSearchFile, copySearchFilePath,
  refreshQuickSearch,
  onSearchFocusRequested,
} from "@/ipc";
import type { FileSearchRequest, LauncherApp, LauncherSnapshot, SearchFileItem, SearchHotkeyStatus, Settings, RecentSearch } from "@/ipc/types";
import { AppIcon, clearLauncherIconFailures } from "./AppIcon";
import { aliasesAreValid, homeGroups, MAX_ALIASES, MAX_ALIAS_LENGTH, parseAliases, searchApps } from "./model";
import { appResult, fileResult, navigateResults, resultSelection, viewAfterQuery, type SearchView } from "./fileModel";
import { useEverythingStatus, useFileSearch, type FileSearchState } from "./useEverything";
import { FileResultRow } from "./FileResultRow";
import {useSearchPreferences} from "./useSearchPreferences";
import {historyKey,searchInput,shouldRemember} from "./historyModel";
import {RecentSearches,SearchScopeControl} from "./SearchControls";
import {searchShortcut, DEFAULT_SEARCH_SHORTCUTS} from "./searchShortcuts";
import { applyTheme } from "@/theme/presets";
import { DEFAULT_SETTINGS } from "@/stores/settingsStore";
import "./search.css";

const words = {
  zh: {
    title: "快速搜索", search: "搜索应用、文件或文件夹", home: "首页", all: "全部", apps: "应用", folders: "文件夹", files: "文件", browseApps: "浏览全部应用",
    more: "更多", retry: "重试", engineReady: "Everything 已连接", engineDown: "Everything 不可用", engineChecking: "正在检测 Everything…",
    inputNeeded: "输入关键词搜索名称或路径", filesLoading: "正在搜索…", filesEmpty: "没有匹配的结果", appsContinue: "应用搜索仍可使用",
    sort: "排序", sortName: "名称", sortModified: "修改时间", sortSize: "大小", sortFallback: "当前结果未完全应用所选排序", previous: "上一页", next: "下一页",
    copy: "复制路径", reveal: "打开所在位置", copied: "路径已复制", revealed: "已在资源管理器中定位", fileWorking: "正在处理文件…", fileOptions: "文件操作",
    pinned: "固定应用", recent: "最近使用", matches: "搜索结果", add: "添加应用", refresh: "刷新应用",
    settings: "设置", close: "关闭", maximize: "最大化", restoreWindow: "还原窗口", minimize: "最小化", pin: "固定到首页", unpin: "取消固定", aliases: "编辑别名",
    hide: "隐藏应用", restore: "恢复", cancel: "取消", save: "保存", aliasHint: "用逗号或换行分隔多个别名。别名只改变搜索方式，不改变应用名称。",
    aliasExample: "例如：code, vscode, 编辑器", hotkey: "全局快捷键", hotkeyHint: "搜索窗口关闭后仍可使用。修改成功后才会替换原快捷键。",
    hotkeyReady: "快捷键已启用", hotkeyFailed: "快捷键未启用", hidden: "已隐藏的应用", noHidden: "没有隐藏的应用",
    homeEmpty: "把常用应用放在这里", homeHint: "搜索或浏览全部应用，点击图钉固定。通过 s-Aura 打开的应用会出现在最近使用中。",
    noMatch: "没有找到匹配的应用", noMatchHint: "试试应用名称、手动别名，或添加一个便携应用。",
    noApps: "还没有识别到应用", noAppsHint: "刷新 Windows 应用目录，或手动添加 EXE / 快捷方式。",
    loading: "正在读取应用目录…", refreshing: "正在刷新应用目录…", launch: "正在启动…", saving: "正在保存…",
    unavailable: "请在 s-Aura 中打开此页面", browserHint: "应用目录、Everything 搜索和打开操作由桌面端提供。浏览器预览不会调用或模拟这些操作。",
    catalogError: "应用目录尚未完成刷新", recentHint: "只记录通过 s-Aura 打开的应用", stage: "应用 · 文件夹 · 文件",
    count: "个应用", select: "选择", open: "打开", clearClose: "清空 / 关闭", desktop: "桌面应用", packaged: "商店应用",
    emptyPinned: "还没有固定应用", emptyRecent: "启动应用后，会显示在这里", options: "应用操作", aliasTitle: "的搜索别名",
    invalidAliases: "最多 16 个别名，每个最多 80 个字符。", selected: "已选中", notRegistered: "可通过托盘打开",
  },
  en: {
    title: "Quick search", search: "Search apps, files or folders", home: "Home", all: "All", apps: "Apps", folders: "Folders", files: "Files", browseApps: "Browse all apps",
    more: "More", retry: "Retry", engineReady: "Everything connected", engineDown: "Everything unavailable", engineChecking: "Checking Everything…",
    inputNeeded: "Enter keywords to search names or paths", filesLoading: "Searching…", filesEmpty: "No matching results", appsContinue: "App search remains available",
    sort: "Sort", sortName: "Name", sortModified: "Modified", sortSize: "Size", sortFallback: "The requested sort was not fully applied", previous: "Previous", next: "Next",
    copy: "Copy path", reveal: "Show in folder", copied: "Path copied", revealed: "Shown in File Explorer", fileWorking: "Working with file…", fileOptions: "File options",
    pinned: "Pinned", recent: "Recently opened", matches: "Search results", add: "Add app", refresh: "Refresh apps",
    settings: "Settings", close: "Close", maximize: "Maximize", restoreWindow: "Restore window", minimize: "Minimize", pin: "Pin to home", unpin: "Unpin", aliases: "Edit aliases",
    hide: "Hide app", restore: "Restore", cancel: "Cancel", save: "Save", aliasHint: "Separate aliases with commas or new lines. Aliases affect search only; the app name stays unchanged.",
    aliasExample: "For example: code, vscode, editor", hotkey: "Global shortcut", hotkeyHint: "Works while the search window is closed. The previous shortcut is replaced only after a successful change.",
    hotkeyReady: "Shortcut enabled", hotkeyFailed: "Shortcut unavailable", hidden: "Hidden apps", noHidden: "No hidden apps",
    homeEmpty: "Keep your everyday apps here", homeHint: "Search or browse all apps and pin your favorites. Apps opened through s-Aura appear in Recently opened.",
    noMatch: "No matching apps", noMatchHint: "Try an app name or alias, or add a portable application.",
    noApps: "No apps found yet", noAppsHint: "Refresh the Windows app catalog or add an EXE / shortcut.",
    loading: "Loading app catalog…", refreshing: "Refreshing app catalog…", launch: "Opening app…", saving: "Saving…",
    unavailable: "Open this page in s-Aura", browserHint: "The desktop app provides the app catalog, Everything search and open actions. This browser preview does not call or simulate them.",
    catalogError: "The app catalog could not finish refreshing", recentHint: "Only apps opened through s-Aura are recorded", stage: "Apps · Folders · Files",
    count: "apps", select: "Select", open: "Open", clearClose: "Clear / Close", desktop: "Desktop app", packaged: "Store app",
    emptyPinned: "No pinned apps yet", emptyRecent: "Apps will appear here after you open them", options: "App options", aliasTitle: " search aliases",
    invalidAliases: "Use up to 16 aliases, each no longer than 80 characters.", selected: "Selected", notRegistered: "Use the tray to open search",
  },
};

type IconName = "search" | "pin" | "more" | "close" | "refresh" | "plus" | "settings" | "clock" | "arrow" | "folder" | "file" | "maximize" | "restore" | "minimize";
function Icon({ name }: { name: IconName }) {
  const paths: Record<IconName, React.ReactNode> = {
    maximize: <rect x="5" y="5" width="14" height="14" rx="1" />,
    restore: <><path d="M9 5V3h12v12h-2" /><rect x="3" y="9" width="12" height="12" rx="1" /></>,
    minimize: <path d="M5 12h14" />,
    search: <><circle cx="10.5" cy="10.5" r="6.5" /><path d="m16 16 4.5 4.5" /></>,
    pin: <><path d="m8 3 8 0-1.5 6 3 3H6l3-3L8 3Z" /><path d="M12 12v9" /></>,
    more: <><circle cx="5" cy="12" r="1" /><circle cx="12" cy="12" r="1" /><circle cx="19" cy="12" r="1" /></>,
    close: <path d="m6 6 12 12M18 6 6 18" />,
    refresh: <><path d="M20 7v5h-5M4 17v-5h5" /><path d="M6.5 6a8 8 0 0 1 13 6M17.5 18a8 8 0 0 1-13-6" /></>,
    plus: <path d="M12 5v14M5 12h14" />,
    settings: <><path d="M4 7h16M4 17h16" /><circle cx="9" cy="7" r="2" /><circle cx="15" cy="17" r="2" /></>,
    clock: <><circle cx="12" cy="12" r="8" /><path d="M12 7v5l3 2" /></>,
    arrow: <path d="M5 12h14m-5-5 5 5-5 5" />,
    folder: <path d="M3 7a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />,
    file: <><path d="M6 3h8l4 4v14H6V3Z" /><path d="M14 3v5h4M9 12h6M9 16h6" /></>,
  };
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{paths[name]}</svg>;
}

const emptySnapshot: LauncherSnapshot = { apps: [], ready: false, refreshing: false, error: null };
const desktopHost = isTauri();

function SearchApp() {
  const [english, setEnglish] = useState(navigator.language.toLowerCase().startsWith("en"));
  const t = english ? words.en : words.zh;
  const [snapshot, setSnapshot] = useState<LauncherSnapshot>(emptySnapshot);
  const [query, setQuery] = useState("");
  const [view, setView] = useState<SearchView>("home");
  const [fileSort, setFileSort] = useState<FileSearchRequest["sort"]>("name");
  const [folderSort, setFolderSort] = useState<FileSearchRequest["sort"]>("name");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busy, setBusy] = useState<"refresh" | "save" | "launch" | "pick" | "file" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ app: LauncherApp; x: number; y: number } | null>(null);
  const [fileMenu, setFileMenu] = useState<{ item: SearchFileItem; x: number; y: number } | null>(null);
  const [aliasApp, setAliasApp] = useState<LauncherApp | null>(null);
  const [aliasDraft, setAliasDraft] = useState("");
  const [maximized, setMaximized] = useState(false);
  const [hotkey, setHotkey] = useState<SearchHotkeyStatus | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const menuElement = useRef<HTMLDivElement>(null);
  const launching = useRef(false);
  const activity = useRef(false);
  const mounted = useRef(true);
  const currentSettings = useRef<Settings>(DEFAULT_SETTINGS);
  const catalogEvents = useRef(0);
  const checkedFailures = useRef(new Set<string>());
  const engine = useEverythingStatus(desktopHost);
  const preferences=useSearchPreferences(desktopHost);
  const shortcuts=preferences.data.shortcuts??DEFAULT_SEARCH_SHORTCUTS;
  const scope=preferences.data.scope;
  const fileAvailable=scope==="quick"||engine.status.available;
  const queriesReady=preferences.ready&&!preferences.changingScope;
  const fileSearch = useFileSearch({ query, category: "file", enabled: desktopHost && queriesReady && (view === "all" || view === "file"), limit: view === "all" ? 12 : 50, sort: view === "all" ? "name" : fileSort, available: fileAvailable, epoch: engine.epoch,scope });
  const folderSearch = useFileSearch({ query, category: "folder", enabled: desktopHost && queriesReady && (view === "all" || view === "folder"), limit: view === "all" ? 8 : 50, sort: view === "all" ? "name" : folderSort, available: fileAvailable, epoch: engine.epoch,scope });
  const currentSearch=searchInput(query,scope,view,fileSort,folderSort as "name"|"modified");
  const currentKey=historyKey(currentSearch);
  const currentKeyRef=useRef(currentKey);currentKeyRef.current=currentKey;
  const recordedKey=useRef("");
  useEffect(()=>{if(!currentKey)recordedKey.current="";},[currentKey]);
  const appsSettled=snapshot.ready&&!snapshot.refreshing&&!snapshot.error;
  const filesSettled=!!fileSearch.page&&!fileSearch.loading&&!fileSearch.error;
  const foldersSettled=!!folderSearch.page&&!folderSearch.loading&&!folderSearch.error;
  const searchSettled=view==="apps"?appsSettled:view==="file"?filesSettled:view==="folder"?foldersSettled:view==="all"&&appsSettled&&filesSettled&&foldersSettled;
  useEffect(()=>{
    if(!currentSearch||!shouldRemember(currentKey,preferences.ready,searchSettled,recordedKey.current,preferences.changingScope))return;
    const entry=currentSearch;
    const timer=window.setTimeout(()=>{
      if(currentKeyRef.current!==currentKey||preferences.scopePending.current)return;
      recordedKey.current=currentKey;
      void preferences.remember(entry,()=>currentKeyRef.current===currentKey&&!preferences.scopePending.current);
    },800);
    return()=>window.clearTimeout(timer);
  },[currentKey,searchSettled,preferences.ready,preferences.changingScope,preferences.remember]);

  const applySettings = useCallback((settings: Settings) => {
    currentSettings.current = settings;
    setEnglish(settings.language === "system" ? navigator.language.toLowerCase().startsWith("en") : settings.language === "en-US");
    applyTheme(settings);
  }, []);

  useEffect(() => {
    mounted.current = true;
    input.current?.focus();
    const systemTheme = matchMedia("(prefers-color-scheme: dark)");
    const syncSystemTheme = () => {
      applyTheme(currentSettings.current, systemTheme.matches);
    };
    syncSystemTheme();
    systemTheme.addEventListener("change", syncSystemTheme);
    if (!desktopHost) {
      setSnapshot({ ...emptySnapshot, ready: true });
      return () => { mounted.current = false; systemTheme.removeEventListener("change", syncSystemTheme); };
    }
    const unlisteners: (() => void)[] = [];
    const register = (promise: Promise<() => void>) => {
      void promise.then((unlisten) => mounted.current ? unlisteners.push(unlisten) : unlisten()).catch(() => {});
    };
    let receivedSnapshot = false;
    register(onLauncherAppsChanged((next) => { receivedSnapshot = true; catalogEvents.current += 1; if (mounted.current) setSnapshot(next); }));
    register(onSettingsChanged(applySettings));
    register(onSearchFocusRequested(()=>{if(!document.querySelector("[role='dialog']")){setMenu(null);setFileMenu(null);input.current?.focus();input.current?.select();}}));
    register(getCurrentWindow().onFocusChanged(({ payload }) => {
      if (payload) {
        if (!document.querySelector("[role='dialog']") && document.activeElement===document.body) input.current?.focus();
        void getSearchHotkey().then((next) => { if (mounted.current) setHotkey(next); }).catch(() => {});
      }
    }));
    const syncMaximized = () => { void getCurrentWindow().isMaximized().then((value) => { if (mounted.current) setMaximized(value); }).catch(() => {}); };
    syncMaximized();
    register(getCurrentWindow().onResized(syncMaximized));
    void getLauncherSnapshot().then((next) => { if (mounted.current && !receivedSnapshot) setSnapshot(next); })
      .catch((reason) => { if (mounted.current && !receivedSnapshot) { setError(String(reason)); setSnapshot({ ...emptySnapshot, ready: true }); } });
    void loadSettings().then((settings) => { if (mounted.current) applySettings(settings); }).catch(() => {});
    void getSearchHotkey().then((next) => { if (mounted.current) setHotkey(next); }).catch(() => {});
    return () => { mounted.current = false; systemTheme.removeEventListener("change", syncSystemTheme); unlisteners.forEach((unlisten) => unlisten()); };
  }, [applySettings]);

  useEffect(() => {
    if (!menu && !fileMenu) return;
    const outside = (event: PointerEvent) => {
      if (!menuElement.current?.contains(event.target as Node)) { setMenu(null); setFileMenu(null); }
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [menu, fileMenu]);

  useEffect(() => {
    if (!menu && !fileMenu && !aliasApp) input.current?.focus();
  }, [menu, fileMenu, aliasApp]);

  const groups = useMemo(() => homeGroups(snapshot.apps), [snapshot.apps]);
  const matches = useMemo(() => searchApps(snapshot.apps, query), [snapshot.apps, query]);
  const displayed = useMemo(() => {
    if (view === "home") return [...groups.pinned, ...groups.recent].map(appResult);
    if (view === "apps") return matches.map(appResult);
    if (view === "folder") return (folderSearch.page?.items || []).map(fileResult);
    if (view === "file") return (fileSearch.page?.items || []).map(fileResult);
    return [...matches.slice(0, 6).map(appResult), ...(folderSearch.page?.items || []).map(fileResult), ...(fileSearch.page?.items || []).map(fileResult)];
  }, [view, matches, groups, folderSearch.page, fileSearch.page]);
  const selected = displayed.find((item) => item.id === selectedId);
  const selectedLocation = selected?.type === "app" ? selected.app.location : selected?.file.path;
  useEffect(() => { setSelectedId((id) => resultSelection(displayed, id)); }, [displayed]);
  useEffect(() => { setNotice(null); }, [selectedId, query, view]);
  useEffect(() => { checkedFailures.current.clear(); }, [query]);
  useEffect(() => {
    const newFailures = [fileSearch.error, folderSearch.error].filter((message): message is string => !!message && !checkedFailures.current.has(message));
    if (newFailures.length) { newFailures.forEach((message) => checkedFailures.current.add(message)); void engine.retry(); }
  }, [fileSearch.error, folderSearch.error, engine.retry]);
  useEffect(() => {
    const node = content.current?.querySelector<HTMLElement>(".app-card.is-selected, .file-result-row.is-selected");
    node?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  const closeWindow = useCallback(async () => {
    if (!desktopHost) return;
    try { await getCurrentWindow().close(); } catch (reason) { setError(String(reason)); }
  }, []);

  const openSettings = async () => {
    setMenu(null); setFileMenu(null);
    try { await openSettingsWindow("search"); } catch (reason) { setError(String(reason)); }
  };

  const toggleMaximize = async () => {
    if (!desktopHost) return;
    try {
      const window = getCurrentWindow();
      await window.toggleMaximize();
      setMaximized(await window.isMaximized());
    } catch (reason) { setError(String(reason)); }
  };

  const runSnapshotAction = async (action: () => Promise<LauncherSnapshot>, kind: "save" | "refresh" | "pick"): Promise<boolean> => {
    if (!desktopHost || activity.current) return false;
    activity.current = true;
    const eventCount = catalogEvents.current;
    setError(null); setBusy(kind); setMenu(null); setFileMenu(null);
    try {
      const next = await action();
      if (mounted.current) {
        // 命令返回期间若收到更新事件，保留事件中的较新目录。
        if (catalogEvents.current === eventCount) setSnapshot(next);
        if (kind === "refresh") clearLauncherIconFailures();
      }
      return true;
    } catch (reason) { if (mounted.current) setError(String(reason)); return false; }
    finally { activity.current = false; if (mounted.current) setBusy(null); }
  };

  const launch = async (app: LauncherApp) => {
    if (!desktopHost || activity.current || launching.current) return;
    launching.current = true; activity.current = true; setBusy("launch"); setError(null); setMenu(null); setFileMenu(null);
    const entry=currentSearch;
    try { await launchLauncherApp(app.id); if(entry){recordedKey.current=historyKey(entry);await preferences.remember(entry);} await closeWindow(); }
    catch (reason) { if (mounted.current) setError(String(reason)); }
    finally { launching.current = false; activity.current = false; if (mounted.current) setBusy(null); }
  };

  const actOnFile = async (item: SearchFileItem, action: "open" | "reveal" | "copy") => {
    if (!desktopHost || activity.current) return;
    activity.current = true; setBusy(action === "open" ? "launch" : "file"); setError(null); setNotice(null); setMenu(null); setFileMenu(null);
    try {
      if (action === "open") { const entry=currentSearch;await openSearchFile(item.id);if(entry){recordedKey.current=historyKey(entry);await preferences.remember(entry);}await closeWindow(); }
      else if (action === "reveal") { await revealSearchFile(item.id); if (mounted.current) setNotice(t.revealed); }
      else { await copySearchFilePath(item.id); if (mounted.current) setNotice(t.copied); }
    } catch (reason) { if (mounted.current) setError(String(reason)); }
    finally { activity.current = false; if (mounted.current) setBusy(null); }
  };

  const changeQuery = (next: string) => {
    setQuery(next); setView((current) => viewAfterQuery(current, next)); setSelectedId(null); setMenu(null); setFileMenu(null);
  };

  const changeView = (next: SearchView) => {
    setView(next); if (next === "home") setQuery(""); setSelectedId(null); setMenu(null); setFileMenu(null); input.current?.focus();
  };
  const replaySearch=async(entry:RecentSearch)=>{
    if(preferences.busy||busy)return;
    if(!await preferences.changeScope(entry.scope))return;
    setQuery(entry.query);setView(entry.view);setFileSort(entry.fileSort);setFolderSort(entry.folderSort);
    setSelectedId(null);setMenu(null);setFileMenu(null);input.current?.focus();
  };

  const openMenu = (app: LauncherApp, x: number, y: number) => {
    setSelectedId(appResult(app).id); setFileMenu(null);
    setMenu({ app, x: Math.max(8, Math.min(x, window.innerWidth - 212)), y: Math.max(8, Math.min(y, window.innerHeight - 154)) });
  };

  const openFileMenu = (item: SearchFileItem, x: number, y: number) => {
    setSelectedId(fileResult(item).id); setMenu(null);
    setFileMenu({ item, x: Math.max(8, Math.min(x, window.innerWidth - 212)), y: Math.max(8, Math.min(y, window.innerHeight - 154)) });
  };
  const refreshCurrentSearch=async()=>{
    if(activity.current||preferences.busy)return;
    setSelectedId(null);
    try{
      if(view==="home"||view==="apps"){await runSnapshotAction(refreshLauncherApps,"refresh");return;}
      if(scope==="quick"){await refreshQuickSearch();fileSearch.retry();folderSearch.retry();}
      else await engine.retry();
      if(view==="all")void runSnapshotAction(refreshLauncherApps,"refresh");
    }catch(reason){setError(String(reason));}
  };

  const handleKeys = (event: React.KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return;
    const shortcut=searchShortcut({...event,composing:event.nativeEvent.isComposing,dialog:!!aliasApp,menu:!!menu||!!fileMenu},shortcuts);
    if(shortcut && !["navigate","open","dismiss"].includes(shortcut.type)){
      event.preventDefault();
      if(shortcut.type==="focus"){setMenu(null);setFileMenu(null);input.current?.focus();input.current?.select();return;}
      if(busy||preferences.busy)return;
      if(shortcut.type==="view")changeView(shortcut.view);
      else if(shortcut.type==="scope"&&preferences.ready){setSelectedId(null);void preferences.changeScope(scope==="quick"?"all":"quick");}
      else if(shortcut.type==="refresh")void refreshCurrentSearch();
      else if(shortcut.type==="reveal"&&selected?.type==="file")void actOnFile(selected.file,"reveal");
      else if(shortcut.type==="page"){
        const current=view==="file"?fileSearch:view==="folder"?folderSearch:null;
        if(current?.page&&!current.loading){if(shortcut.delta>0&&current.page.hasMore)current.next();else if(shortcut.delta<0&&current.page.offset>0)current.previous();}
      }
      return;
    }
    if ((menu || fileMenu) && event.key === "Tab") {
      event.preventDefault(); setMenu(null); setFileMenu(null); input.current?.focus(); return;
    }
    if (aliasApp && event.key === "Tab") {
      const dialog = document.querySelector("[role='dialog']");
      const nodes = dialog?.querySelectorAll<HTMLElement>("button:not(:disabled), input:not(:disabled), textarea:not(:disabled)");
      if (nodes?.length) {
        const first = nodes[0]; const last = nodes[nodes.length - 1];
        if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
        else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
      }
      return;
    }
    if (shortcut?.type === "dismiss") {
      event.preventDefault();
      if (menu) setMenu(null);
      else if (fileMenu) setFileMenu(null);
      else if (aliasApp) setAliasApp(null);
      else if (query) { changeQuery(""); input.current?.focus(); }
      else void closeWindow();
      return;
    }
    if (menu || fileMenu || aliasApp || busy) return;
    const target = event.target as HTMLElement;
    const cardButton = target.closest<HTMLButtonElement>(".app-card-main, .file-row-main");
    if (target !== input.current && !cardButton && target.closest("button, input, textarea, select")) return;
    if (shortcut?.type === "navigate") {
      if (target === input.current && shortcut.key !== "ArrowDown") return;
      event.preventDefault();
      const grid = content.current?.querySelector(".app-grid");
      const columns = grid ? getComputedStyle(grid).gridTemplateColumns.split(" ").length : 1;
      const nextId = navigateResults(displayed, target===input.current?null:selectedId, shortcut.key, columns);
      setSelectedId(nextId);
      if(nextId===null){if(cardButton)input.current?.focus();return;}
      Array.from(content.current?.querySelectorAll<HTMLButtonElement>(".app-card-main, .file-row-main") || [])
        .find((button) => button.dataset.resultId === nextId)?.focus();
    } else if (shortcut?.type === "open" && selected) {
      event.preventDefault();
      if (selected.type === "app") void launch(selected.app); else void actOnFile(selected.file, "open");
    }
  };

  const card = (app: LauncherApp) => <article key={app.id} className={"app-card" + (selectedId === appResult(app).id ? " is-selected" : "")}
    onContextMenu={(event) => { event.preventDefault(); openMenu(app, event.clientX, event.clientY); }}>
    <button className="app-card-main" data-app-id={app.id} data-result-id={appResult(app).id} title={app.location} aria-pressed={selectedId === appResult(app).id} disabled={busy === "launch"}
      onFocus={() => setSelectedId(appResult(app).id)} onClick={() => setSelectedId(appResult(app).id)} onDoubleClick={() => void launch(app)}>
      <AppIcon id={app.id} />
      <span className="app-card-copy"><span className="app-name">{app.name}</span>
        <span className="app-detail">{app.aliases.length ? app.aliases.join(" · ") : app.kind === "packaged" ? t.packaged : t.desktop}</span></span>
    </button>
    <div className="app-card-actions">
      <button className={"icon-button pin-button" + (app.pinned ? " is-pinned" : "")} title={app.pinned ? t.unpin : t.pin}
        aria-label={(app.pinned ? t.unpin : t.pin) + " · " + app.name} disabled={!!busy}
        onClick={() => void runSnapshotAction(() => updateLauncherApp(app.id, { pinned: !app.pinned }), "save")}><Icon name="pin" /></button>
      <button className="icon-button" title={t.options} aria-label={t.options + " · " + app.name} disabled={!!busy}
        onClick={(event) => { const rect = event.currentTarget.getBoundingClientRect(); openMenu(app, rect.right - 200, rect.bottom + 4); }}><Icon name="more" /></button>
    </div>
  </article>;

  const section = (title: string, apps: LauncherApp[], empty: string, icon: IconName) => <section className="app-section">
    <div className="section-heading"><span><Icon name={icon} />{title}</span><span className="section-count">{apps.length}</span></div>
    {apps.length ? <div className="app-grid">{apps.map(card)}</div> : <p className="section-empty">{empty}</p>}
  </section>;

  const appMatches = (summary = false) => <section className="app-section">
    <div className="section-heading"><span>{t.apps}</span><div className="group-heading-actions"><span className="section-count">{matches.length}</span>
      {summary && matches.length > 6 && <button className="text-button group-more" onClick={() => changeView("apps")}>{t.more}<Icon name="arrow" /></button>}</div></div>
    {!snapshot.ready && !snapshot.apps.length && !snapshot.error ? <p className="section-empty" role="status">{t.loading}</p> :
      matches.length ? <div className="app-grid">{(summary ? matches.slice(0, 6) : matches).map(card)}</div> :
        <p className="section-empty">{query.trim() ? t.noMatch : t.noApps}</p>}
  </section>;

  const fileSection = (category: "file" | "folder", state: FileSearchState, summary = false) => {
    const page = state.page;
    const currentSort = category === "file" ? fileSort : folderSort;
    return <section className="app-section file-section" data-category={category}>
      <div className="section-heading"><span><Icon name={category} />{category === "file" ? t.files : t.folders}</span>
        <div className="group-heading-actions"><span className="section-count">{page?.total ?? (state.loading ? "…" : "—")}</span>
          {summary && page && page.total > page.items.length && <button className="text-button group-more" onClick={() => changeView(category)}>{t.more}<Icon name="arrow" /></button>}
          {!summary && <label className="file-sort"><span>{t.sort}</span><select aria-label={t.sort} value={currentSort} onChange={(event) => {
            const next = event.target.value as FileSearchRequest["sort"];
            if (category === "file") setFileSort(next); else setFolderSort(next); setSelectedId(null);
          }}><option value="name">{scope==="quick"?(english?"Relevance":"相关性"):t.sortName}</option><option value="modified">{t.sortModified}</option>{category === "file" && <option value="size">{t.sortSize}</option>}</select></label>}
        </div>
      </div>
      {!query.trim() ? <p className="section-empty">{t.inputNeeded}</p> : engine.checking && !fileAvailable ?
        <p className="section-empty" role="status">{t.engineChecking}</p> : !fileAvailable ?
          <div className="file-query-notice"><p>{engine.status.error || t.engineDown}</p><span>{t.appsContinue}</span><button className="text-button" disabled={engine.checking} onClick={() => void engine.retry()}>{t.retry}</button></div> :
          state.loading ? <p className="section-empty" role="status">{t.filesLoading}</p> : state.error ?
            <div className="file-query-notice" role="alert"><p>{state.error}</p><button className="text-button" onClick={state.retry}>{t.retry}</button></div> :
            page?.items.length ? <div className="file-list">{page.items.map((item) => <FileResultRow key={item.id} item={item} selected={selectedId === fileResult(item).id}
              busy={!!busy} english={english} onSelect={() => setSelectedId(fileResult(item).id)} onOpen={() => void actOnFile(item, "open")}
              onReveal={() => void actOnFile(item, "reveal")} onCopy={() => void actOnFile(item, "copy")} onMenu={(x, y) => openFileMenu(item, x, y)} />)}</div> :
              <p className="section-empty">{t.filesEmpty}</p>}
      {page && !page.sortApplied && <p className="file-sort-notice">{t.sortFallback}</p>}
      {!summary && page && <div className="file-pagination"><span>{page.items.length ? page.offset + 1 : 0}–{page.items.length ? page.offset + page.items.length : 0} / {page.total}</span><div>
        <button className="text-button" data-testid={category + "-previous"} disabled={state.loading || page.offset === 0} onClick={state.previous}>{t.previous}</button>
        <button className="text-button" data-testid={category + "-next"} disabled={state.loading || !page.hasMore} onClick={state.next}>{t.next}</button>
      </div></div>}
    </section>;
  };

  const saveAliases = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!aliasApp) return;
    const aliases = parseAliases(aliasDraft);
    if (!aliasesAreValid(aliases)) { setError(t.invalidAliases); return; }
    const saved = await runSnapshotAction(() => updateLauncherApp(aliasApp.id, { aliases }), "save");
    // 只有后端保存成功才关闭表单。
    if (mounted.current && saved) setAliasApp(null);
  };

  return <main className={"launcher-shell" + (maximized ? " is-maximized" : "")} onKeyDown={handleKeys}>
    <header className="launcher-header" data-tauri-drag-region onDoubleClick={(event) => { if (!(event.target as HTMLElement).closest("button")) void toggleMaximize(); }}>
      <div className="brand" data-tauri-drag-region><span className="brand-mark" data-tauri-drag-region>✦</span><strong data-tauri-drag-region>s-Aura</strong><span className="brand-label" data-tauri-drag-region>{t.title}</span></div>
      <div className="header-actions">
        <button className="icon-button" aria-label={t.settings} title={t.settings} disabled={!desktopHost} onClick={() => void openSettings()}><Icon name="settings" /></button>
        <button className="icon-button" aria-label={t.minimize} title={t.minimize} disabled={!desktopHost} onClick={() => { void getCurrentWindow().minimize().catch((reason) => setError(String(reason))); }}><Icon name="minimize" /></button>
        <button className="icon-button" data-testid="window-maximize" aria-label={maximized ? t.restoreWindow : t.maximize} title={maximized ? t.restoreWindow : t.maximize} disabled={!desktopHost} onClick={() => void toggleMaximize()}><Icon name={maximized ? "restore" : "maximize"} /></button>
        <button className="icon-button close-button" aria-label={t.close} title={t.close} disabled={!desktopHost} onClick={() => void closeWindow()}><Icon name="close" /></button>
      </div>
    </header>

    <div className="search-area"><div className="search-field"><Icon name="search" />
      <input ref={input} data-testid="search-input" value={query} placeholder={t.search} aria-label={t.search} spellCheck={false} autoComplete="off"
        onChange={(event) => changeQuery(event.target.value)} />
      {query ? <button className="icon-button" aria-label={t.cancel} onClick={() => { changeQuery(""); input.current?.focus(); }}><Icon name="close" /></button> : <kbd>{hotkey?.shortcut || "Ctrl+Alt+Space"}</kbd>}
    </div></div>

    <SearchScopeControl scope={scope} english={english} disabled={!desktopHost||!preferences.ready||preferences.busy||!!busy} onChange={(next)=>{if(next!==scope){setSelectedId(null);void preferences.changeScope(next);}}}/>
    {preferences.error&&<div className="error-banner" role="alert"><span>{preferences.error}</span><button className="text-button" onClick={()=>void preferences.reload()}>{t.retry}</button></div>}
    <div className="launcher-toolbar"><nav aria-label={t.title}>
      {(["home", "all", "apps", "folder", "file"] as SearchView[]).map((item) => <button key={item} data-testid={"tab-" + item} aria-pressed={view === item}
        className={view === item ? "view-tab active" : "view-tab"} onClick={() => changeView(item)}>
        {item === "home" ? t.home : item === "all" ? t.all : item === "apps" ? t.apps : item === "folder" ? t.folders : t.files}
        {item === "apps" && <span>{matches.length}</span>}
      </button>)}
    </nav><div className="toolbar-actions">
      <button className="text-button" disabled={!desktopHost || !!busy} onClick={() => void runSnapshotAction(pickLauncherApp, "pick")}><Icon name="plus" /><span>{t.add}</span></button>
      <button className={"icon-button" + (busy === "refresh" || snapshot.refreshing ? " is-spinning" : "")} title={t.refresh} aria-label={t.refresh}
        disabled={!desktopHost || !!busy || snapshot.refreshing} onClick={() => void runSnapshotAction(refreshLauncherApps, "refresh")}><Icon name="refresh" /></button>
    </div></div>

    {desktopHost && <div className="everything-status" data-engine-state={scope==="quick"?"quick":engine.checking ? "checking" : engine.status.available ? "available" : "unavailable"}>
      <span className={"engine-indicator" + (fileAvailable ? " connected" : "")} />
      <span className="engine-label" title={scope==="quick"?"Desktop":engine.status.error || "Everything"}>{scope==="quick"?(english?"Quick search · apps and desktop":"快速搜索 · 应用与桌面顶层"):engine.checking ? t.engineChecking : engine.status.available ? t.engineReady + (engine.status.version ? " · " + engine.status.version : "") : t.engineDown + " · " + t.appsContinue}</span>
      <button className="text-button" data-testid="everything-retry" disabled={scope==="all"&&engine.checking} onClick={() => {if(scope==="quick")void refreshCurrentSearch();else void engine.retry();}}>{t.retry}</button>
    </div>}

    {(error || snapshot.error) && <div className="error-banner" role="alert"><span>{error || snapshot.error}</span><button className="icon-button" aria-label={t.close} onClick={() => { setError(null); setSnapshot((current) => ({ ...current, error: null })); }}><Icon name="close" /></button></div>}
    {hotkey && !hotkey.registered && hotkey.error && <div className="shortcut-notice" role="status"><span>{t.hotkeyFailed} · {t.notRegistered}</span><button className="text-button" onClick={() => void openSettings()}>{t.settings}</button></div>}

    <div className="launcher-content" ref={content} tabIndex={-1}>
      {desktopHost&&view==="home"&&<RecentSearches entries={preferences.data.history} english={english} disabled={preferences.busy||!!busy} onReplay={(entry)=>void replaySearch(entry)} onRemove={(id)=>void preferences.remove(id)} onClear={()=>void preferences.clear()}/>}
      {!desktopHost ? <div className="empty-state"><span className="empty-symbol"><Icon name="search" /></span><h1>{t.unavailable}</h1><p>{t.browserHint}</p></div> :
        view === "all" ? <>{appMatches(true)}{fileSection("folder", folderSearch, true)}{fileSection("file", fileSearch, true)}</> :
          view === "apps" ? appMatches() : view === "folder" ? fileSection("folder", folderSearch) : view === "file" ? fileSection("file", fileSearch) :
            !snapshot.ready && !snapshot.apps.length && !snapshot.error ? <div className="loading-state" role="status"><span className="loading-dot" />{t.loading}</div> :
              groups.pinned.length || groups.recent.length ? <>
              {section(t.pinned, groups.pinned, t.emptyPinned, "pin")}
              {section(t.recent, groups.recent, t.emptyRecent, "clock")}
            </> : <div className="empty-state home-empty"><span className="empty-symbol"><Icon name="pin" /></span><h1>{t.homeEmpty}</h1><p>{t.homeHint}</p>
              <button className="primary-button" onClick={() => changeView("apps")}>{t.browseApps}<Icon name="arrow" /></button></div>}
    </div>

    <footer className="launcher-footer"><div className="footer-status" title={selectedLocation || t.recentHint}>
      <span className={"status-dot" + (busy || snapshot.refreshing ? " working" : "")} />
      <span>{busy === "launch" ? t.launch : busy === "file" ? t.fileWorking : busy === "save" ? t.saving : snapshot.refreshing || busy === "refresh" ? t.refreshing : notice || selectedLocation || t.stage}</span>
    </div><div className="key-hints"><span><kbd>{shortcuts.up=== "ArrowUp"&&shortcuts.down==="ArrowDown"?"↑↓":shortcuts.up+" / "+shortcuts.down}</kbd>{t.select}</span><span><kbd>{shortcuts.open==="Enter"?"↵":shortcuts.open}</kbd>{t.open}</span><span><kbd>{shortcuts.dismiss==="Escape"?"Esc":shortcuts.dismiss}</kbd>{t.clearClose}</span></div></footer>

    {menu && <div className="app-menu" ref={menuElement} role="menu" aria-label={t.options} style={{ left: menu.x, top: menu.y }} onKeyDown={(event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      const buttons = Array.from(menuElement.current?.querySelectorAll<HTMLButtonElement>("button") || []);
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(current + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length]?.focus();
    }}>
      <button role="menuitem" autoFocus onClick={() => void runSnapshotAction(() => updateLauncherApp(menu.app.id, { pinned: !menu.app.pinned }), "save")}><Icon name="pin" />{menu.app.pinned ? t.unpin : t.pin}</button>
      <button role="menuitem" onClick={() => { setAliasApp(menu.app); setAliasDraft(menu.app.aliases.join(", ")); setMenu(null); setError(null); }}><Icon name="settings" />{t.aliases}</button>
      <button role="menuitem" onClick={() => void runSnapshotAction(() => updateLauncherApp(menu.app.id, { hidden: true }), "save")}><Icon name="close" />{t.hide}</button>
    </div>}

    {fileMenu && <div className="app-menu file-menu" ref={menuElement} role="menu" aria-label={t.fileOptions} style={{ left: fileMenu.x, top: fileMenu.y }} onKeyDown={(event) => {
      if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
      event.preventDefault();
      const buttons = Array.from(menuElement.current?.querySelectorAll<HTMLButtonElement>("button") || []);
      const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
      buttons[(current + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length]?.focus();
    }}>
      <button role="menuitem" autoFocus onClick={() => void actOnFile(fileMenu.item, "open")}><Icon name="arrow" />{t.open}</button>
      <button role="menuitem" onClick={() => void actOnFile(fileMenu.item, "reveal")}><Icon name="folder" />{t.reveal}</button>
      <button role="menuitem" onClick={() => void actOnFile(fileMenu.item, "copy")}><Icon name="file" />{t.copy}</button>
    </div>}

    {aliasApp && <div className="dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget && !busy) setAliasApp(null); }}>
      <form className="launcher-dialog" role="dialog" aria-modal="true" aria-labelledby="alias-title" onSubmit={(event) => void saveAliases(event)}>
        <div className="dialog-heading"><h2 id="alias-title">{aliasApp.name}{t.aliasTitle}</h2><button className="icon-button" type="button" aria-label={t.close} onClick={() => setAliasApp(null)}><Icon name="close" /></button></div>
        <p>{t.aliasHint}</p><textarea autoFocus aria-label={t.aliases} value={aliasDraft} placeholder={t.aliasExample} rows={3} maxLength={MAX_ALIASES * MAX_ALIAS_LENGTH * 2 + MAX_ALIASES * 2} onChange={(event) => setAliasDraft(event.target.value)} />
        {error && <p className="inline-error" role="alert">{error}</p>}
        <div className="dialog-actions"><button className="text-button" type="button" onClick={() => setAliasApp(null)} disabled={!!busy}>{t.cancel}</button><button className="primary-button" type="submit" disabled={!!busy}>{busy === "save" ? t.saving : t.save}</button></div>
      </form>
    </div>}

  </main>;
}

ReactDOM.createRoot(document.getElementById("root")!).render(<SearchApp />);
