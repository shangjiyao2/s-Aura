import type { LauncherApp } from "@/ipc/types";
import {scoreValues} from "./fuzzyMatch";

/** 名称与别名使用普通文本匹配，不解释命令或 Everything 搜索语法。 */
export function normalizeQuery(value: string): string {
  return value.normalize("NFKC").trim().toLocaleLowerCase();
}

export function matchRank(app: LauncherApp, query: string): number {
  return scoreValues([app.name,...app.aliases],query)?.rank ?? Number.POSITIVE_INFINITY;
}

export function searchApps(apps: LauncherApp[], query: string): LauncherApp[] {
  return apps
    .filter((app) => !app.hidden)
    .map(app=>({app,score:scoreValues([app.name,...app.aliases],query)}))
    .filter((entry)=>entry.score!==null)
    .sort((left, right) => {
      const a=left.app,b=right.app,sa=left.score!,sb=right.score!;
      return sa.rank-sb.rank || (sa.rank>=3 ? sa.penalty-sb.penalty : 0) ||
      Number(b.pinned) - Number(a.pinned) ||
      b.lastUsed - a.lastUsed ||
      b.launchCount - a.launchCount ||
      a.name.localeCompare(b.name, "zh-CN", { numeric: true }) ||
      a.id.localeCompare(b.id);
    }).map(entry=>entry.app);
}

export function homeGroups(apps: LauncherApp[], recentLimit = 8) {
  const visible = apps.filter((app) => !app.hidden);
  // 保留后端的固定顺序，避免刷新首页时打乱用户的手动固定顺序。
  const pinned = visible.filter((app) => app.pinned);
  const recent = visible
    .filter((app) => !app.pinned && app.lastUsed > 0)
    .sort((a, b) => b.lastUsed - a.lastUsed || b.launchCount - a.launchCount || a.id.localeCompare(b.id))
    .slice(0, recentLimit);
  return { pinned, recent };
}

export function parseAliases(value: string): string[] {
  const aliases = value.split(/[,，;；\n]+/).map((alias) => alias.trim()).filter(Boolean);
  const seen = new Set<string>();
  return aliases.filter((alias) => {
    // 与后端 to_ascii_lowercase 一致，保留用户第一次输入的大小写。
    const key = alias.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export const MAX_ALIASES = 16;
export const MAX_ALIAS_LENGTH = 80;

export function aliasesAreValid(aliases: string[]): boolean {
  return aliases.length <= MAX_ALIASES && aliases.every((alias) => [...alias].length <= MAX_ALIAS_LENGTH);
}

/** 后台更新保持当前选择；输入改变时由页面明确重新选择。 */
export function preserveSelection(apps: LauncherApp[], selectedId: string | null): string | null {
  return apps.some((app) => app.id === selectedId) ? selectedId : apps[0]?.id ?? null;
}

export function moveSelection(
  apps: LauncherApp[], selectedId: string | null, delta: number,
): string | null {
  if (!apps.length) return null;
  const current = apps.findIndex((app) => app.id === selectedId);
  const next = current < 0 ? 0 : Math.max(0, Math.min(apps.length - 1, current + delta));
  return apps[next].id;
}
