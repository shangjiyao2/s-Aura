/** 与 Rust 侧 IPC 契约对应的共享类型（架构文档 §5） */

export type ItemKind = "file" | "folder" | "lnk" | "virtual";

export interface ArchiveNotice { path:string; reason:string; }
export interface ArchivePlanItem { id:string; source:string; destination:string; name:string; kind:"file"|"folder"; bytes:number; }
export interface ArchivePlan { id:string; root:string; items:ArchivePlanItem[]; retained:ArchiveNotice[]; totalBytes:number; }
export interface ArchiveHistoryItem { source:string; destination:string; name:string; status:"planned"|"moving"|"completed"|"failed"|"restoring"|"restored"|"uncertain"; error:string|null; }
export interface ArchiveHistoryEntry { id:string; root:string; createdAt:number; state:"running"|"completed"|"partial"|"interrupted"|"restoring"|"restored"; items:ArchiveHistoryItem[]; error:string|null; canUndo:boolean; canRecover:boolean; }
export interface ArchiveProgress { operationId:string; completed:number; total:number; phase:string; }

/** 应用启动器独立模型；商店应用的 id 不等同文件路径。 */
export interface LauncherApp {
  id: string;
  name: string;
  kind: "desktop" | "packaged";
  source: "startMenu" | "windows" | "desktop" | "custom";
  location: string;
  aliases: string[];
  pinned: boolean;
  hidden: boolean;
  lastUsed: number;
  launchCount: number;
}

export interface LauncherSnapshot {
  apps: LauncherApp[];
  ready: boolean;
  refreshing: boolean;
  error: string | null;
}

export interface LauncherAppPatch {
  pinned?: boolean;
  hidden?: boolean;
  aliases?: string[];
}

export interface SearchHotkeyStatus {
  shortcut: string;
  registered: boolean;
  error: string | null;
}

export interface EverythingStatus {
  available: boolean;
  version: string | null;
  error: string | null;
}

export type SearchFileKind = "file" | "folder";
export type SearchFileSort = "name" | "modified" | "size";
export type SearchScope = "quick" | "all";
export type RecentSearchView = "all" | "apps" | "folder" | "file";
export interface RecentSearchInput {
  query: string; scope: SearchScope; view: RecentSearchView;
  fileSort: SearchFileSort; folderSort: "name" | "modified";
}
export interface RecentSearch extends RecentSearchInput { id: string; at: number; }
export type SearchShortcutId = "focus" | "focusAlternate" | "home" | "all" | "apps" | "folder" | "file" | "scope" | "refresh" | "reveal" | "previous" | "next" | "down" | "up" | "left" | "right" | "open" | "dismiss";
export type SearchShortcutBindings = Record<SearchShortcutId, string>;
export interface SearchPreferences { scope: SearchScope; history: RecentSearch[]; shortcuts?: SearchShortcutBindings; }

export interface SearchFileItem {
  id: string;
  name: string;
  path: string;
  parentPath: string;
  kind: SearchFileKind;
  extension: string;
  size: number | null;
  modified: number | null;
}

export interface FileSearchRequest {
  scope?: SearchScope;
  query: string;
  category: SearchFileKind;
  offset: number;
  limit: number;
  sort: SearchFileSort;
  requestId: number;
}

export interface FileSearchPage {
  items: SearchFileItem[];
  total: number;
  offset: number;
  limit: number;
  hasMore: boolean;
  requestId: number;
  sortApplied: boolean;
}

export interface DesktopItem {
  id: string;
  kind: ItemKind;
  path: string;
  displayName: string;
  ext: string;
  isBroken: boolean;
  /** Display metadata; unknown values stay null and never authorize file operations. */
  size?: number | null;
  modified?: number | null;
  version?: string;
}

export interface OrganizationGroup {
  monitor: string;
  fenceId: string;
  title: string;
  itemIds: string[];
}

export interface OrganizationPlan {
  id: string;
  baseline: string;
  groups: OrganizationGroup[];
  unassigned: string[];
  total: number;
  changes: number;
}

export interface OrganizationOutcome {
  operationId: string;
  assigned: number;
  groups: number;
  canUndo: boolean;
}

export interface MonitorInfo {
  id: string;
  /** 显示器指纹：设备名|宽x高，用于布局记忆 */
  fingerprint: string;
  x: number;
  y: number;
  width: number;
  height: number;
  scaleFactor: number;
  isPrimary: boolean;
}

export interface FenceRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface FenceConfig {
  id: string;
  title: string;
  anchor: { xPct: number; yPct: number };
  size: { w: number; h: number };
  collapsed: boolean;
  items: string[];
  /** 视图模式："icons"（默认）| "tiles"（平铺列表） */
  viewMode?: "icons" | "tiles" | "details";
  /** v1.1 贴边收纳："left" | "right" | "top"；null/缺省 = 未贴边 */
  dock?: "left" | "right" | "top" | null;
  /** v1.1.1 单栏收纳方式覆盖；null/缺省 = 跟随全局设置 */
  dockStyle?: "slide" | "drawer" | null;
  /** v1.2 文件夹传送门：目标文件夹绝对路径；非空 = 传送门栏（items 恒空） */
  portalPath?: string | null;
  /** v1.2 传送门排序；null/缺省 = name（文件夹恒前） */
  portalSort?: "name" | "mtime" | "type" | "size" | null;
}

export interface MonitorLayout {
  fences: FenceConfig[];
}

export interface Layout {
  version: number;
  monitors: Record<string, MonitorLayout>;
  unassignedFenceId: string | null;
}

export interface Rule {
  id: string;
  /** 规则名（分类 key 或自定义名） */
  name: string;
  /** 匹配的扩展名列表（小写、不含点）；kind 为 folder 时忽略 */
  exts: string[];
  /** 仅匹配文件夹 */
  matchFolders: boolean;
  /** 目标栅栏标题（栅栏不存在时自动创建） */
  targetFence: string;
  enabled: boolean;
}

export type FenceStyle = "acrylic" | "solid";
export type ThemeMode = "dark" | "light" | "system";
export type ThemePreset = "system" | "light" | "dark" | "black" | "colorful";
export type IconSizeLevel = "small" | "medium" | "large";

export interface Settings {
  version: number;
  language: "zh-CN" | "en-US" | "system";
  autostart: boolean;
  desktopEnabled: boolean;
  searchEnabled: boolean;
  themePreset: ThemePreset;
  /** 自动整理；关闭时未归属图标留在桌面，仍可手动拖入栅栏。 */
  autoArrange: boolean;
  manageSystemIcons: boolean;
  style: FenceStyle;
  opacity: number;
  themeMode: ThemeMode;
  iconSize: IconSizeLevel;
  snapGrid: boolean;
  reducedMotion: boolean;
  onboarded: boolean;
  /** v1.1 贴边收纳开关 */
  edgeDock: boolean;
  /** v1.1.1 贴边收纳默认方式："slide"（QQ 式细条）| "drawer"（抽屉式标题条） */
  dockStyle: "slide" | "drawer";
  /** v1.1 更新源 version.json 地址（空 = 未配置） */
  updateUrl: string;
  /** v1.1 启动时静默检查更新 */
  autoCheckUpdate: boolean;
  /** v1.1 已忽略的更新版本号 */
  ignoredUpdateVersion: string;
  /** v1.1 上次自动检查时间（unix 秒） */
  lastUpdateCheck: number;
}

/** v1.1 检查更新：version.json 契约（deployment.md §更新源） */
export interface UpdateInfo {
  version: string;
  notes: string;
  notesEn: string;
  url: string;
}

export type UpdateStatus =
  | "upToDate"
  | "updateAvailable"
  | "ignored"
  | "unconfigured"
  | "failed";

export interface CheckOutcome {
  status: UpdateStatus;
  current: string;
  info: UpdateInfo | null;
  error: string | null;
}

export interface DesktopItemsChanged {
  added: DesktopItem[];
  removed: string[];
  renamed: { id: string; item: DesktopItem }[];
}
