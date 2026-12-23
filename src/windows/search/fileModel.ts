import type { FileSearchRequest, LauncherApp, SearchFileItem } from "@/ipc/types";

export type SearchView = "home" | "all" | "apps" | "folder" | "file";
export type SearchResult =
  | { id: string; type: "app"; app: LauncherApp }
  | { id: string; type: "file"; file: SearchFileItem };

export const appResult = (app: LauncherApp): SearchResult => ({ id: "app:" + app.id, type: "app", app });
export const fileResult = (file: SearchFileItem): SearchResult => ({ id: "file:" + file.id, type: "file", file });

/** 输入首页关键词后进入全部；显式选定的分类不会被输入覆盖。 */
export function viewAfterQuery(view: SearchView, query: string): SearchView {
  if (view === "home" && query.trim()) return "all";
  if (view === "all" && !query.trim()) return "home";
  return view;
}

export function fileRequestKey(request: Omit<FileSearchRequest, "requestId">): string {
  return JSON.stringify([request.query.trim(), request.category, request.offset, request.limit, request.sort, request.scope??"all"]);
}

export function acceptsFileResponse(expectedId: number, actualId: number, generation: number, currentGeneration: number): boolean {
  return expectedId === actualId && generation === currentGeneration;
}

export function resultSelection(results: SearchResult[], id: string | null): string | null {
  return results.some((result) => result.id === id) ? id : results[0]?.id ?? null;
}

/** 应用按网格移动；跨越应用/文件分组时按真实视觉顺序进入第一行。 */
export function navigateResults(results: SearchResult[], selectedId: string | null, key: string, columns: number): string | null {
  if (!results.length) return null;
  const index = results.findIndex((result) => result.id === selectedId);
  if (index < 0) return results[0].id;
  const appCount = results.findIndex((result) => result.type === "file");
  const appsEnd = appCount < 0 ? results.length : appCount;
  let next = index;
  if (key === "ArrowDown") {
    next = index < appsEnd ? index + Math.max(1, columns) : index + 1;
    if (index < appsEnd && next >= appsEnd && appsEnd < results.length) next = appsEnd;
  } else if (key === "ArrowUp") {
    next = index < appsEnd ? index - Math.max(1, columns) : index - 1;
    if (next < 0) return null;
  } else if (key === "ArrowLeft" && index < appsEnd) next = index - 1;
  else if (key === "ArrowRight" && index < appsEnd) next = Math.min(index + 1, appsEnd - 1);
  return results[Math.max(0, Math.min(results.length - 1, next))].id;
}

export function formatFileSize(size: number | null): string {
  if (size === null || !Number.isFinite(size) || size < 0) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = size; let unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit += 1; }
  return (unit === 0 ? Math.round(value).toString() : value.toFixed(value < 10 ? 1 : 0)) + " " + units[unit];
}

export function formatModified(value: number | null, english: boolean): string {
  if (value === null || !Number.isFinite(value)) return "—";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  return new Intl.DateTimeFormat(english ? "en-US" : "zh-CN", { year: "numeric", month: "2-digit", day: "2-digit" }).format(date);
}
