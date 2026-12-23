import i18n from "@/i18n";
import type { DesktopItem, Rule } from "@/ipc/types";

/**
 * 分类规则引擎（T4-1，需求 P0-3）：有序匹配，首条命中生效。
 * 默认规则的 targetFence 使用 "@category:<key>" 令牌，在此解析为本地化标题。
 */

export function matchRule(item: DesktopItem, rules: Rule[]): Rule | null {
  for (const rule of rules) {
    if (!rule.enabled) continue;
    if (item.kind === "virtual") continue; // 系统图标不参与自动分类
    if (rule.matchFolders) {
      if (item.kind === "folder") return rule;
      continue;
    }
    if (item.ext && rule.exts.includes(item.ext)) return rule;
  }
  return null;
}

/** 解析目标栅栏显示标题："@category:apps" → i18n，其余原样返回。 */
export function resolveFenceTitle(targetFence: string): string {
  const m = targetFence.match(/^@category:(\w+)$/);
  if (m) return i18n.t(`categories.${m[1]}`);
  return targetFence;
}
