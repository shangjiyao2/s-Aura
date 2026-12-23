import type { Settings, ThemePreset } from "@/ipc/types";

export const THEME_PRESETS: { id: ThemePreset; labelKey: string; accent: string; accentDark: string }[] = [
  { id: "light", labelKey: "settings.themeLight", accent: "#247b74", accentDark: "#81c7b9" },
  { id: "dark", labelKey: "settings.themeDark", accent: "#247b74", accentDark: "#81c7b9" },
  { id: "black", labelKey: "settings.themeBlack", accent: "#b5d8d1", accentDark: "#b5d8d1" },
  { id: "colorful", labelKey: "settings.themeColorful", accent: "#7651b5", accentDark: "#c4acf0" },
  { id: "system", labelKey: "settings.themeSystem", accent: "#247b74", accentDark: "#81c7b9" },
];

export function isDarkTheme(settings: Pick<Settings, "themePreset" | "themeMode">, systemDark: boolean) {
  if (settings.themePreset === "black" || settings.themePreset === "dark") return true;
  if (settings.themePreset === "light" || settings.themePreset === "colorful") return false;
  return settings.themeMode === "dark" || (settings.themeMode === "system" && systemDark);
}

export function themeTokens(preset: ThemePreset, dark: boolean) {
  if (preset === "black") return {
    surface: "#000000", sidebar: "#000000", panel: "#090909", panelSoft: "#101010",
    line: "#262626", border: "#383838", text: "#eeeeee", muted: "#a0a0a0",
    accent: "#b5d8d1", accentSolid: "#44786f", accentStrong: "#d2eee8",
    hover: "#161616", selected: "#15201e", accentSoft: "#14201d", accentBorder: "#38534c",
  };
  if (preset === "colorful") return {
    surface: "#f4f0fb", sidebar: "#f8f5ff", panel: "#ffffff", panelSoft: "#f7f4fc",
    line: "#e5dcf1", border: "#d4c5e8", text: "#352944", muted: "#7f728f",
    accent: "#7651b5", accentSolid: "#7651b5", accentStrong: "#57358f",
    hover: "#ece4f8", selected: "#eee5fb", accentSoft: "#eee5fb", accentBorder: "#d0bbea",
  };
  return dark ? {
    surface: "#141a1f", sidebar: "#181f24", panel: "#1e272d", panelSoft: "#222c33",
    line: "#2b373f", border: "#3a4851", text: "#e4ecef", muted: "#8d9da5",
    accent: "#81c7b9", accentSolid: "#2f8f85", accentStrong: "#a0d9cf",
    hover: "#27333a", selected: "#243630", accentSoft: "#213b37", accentBorder: "#315852",
  } : {
    surface: "#f3f6f7", sidebar: "#ffffff", panel: "#ffffff", panelSoft: "#f7f9fa",
    line: "#e3e9ec", border: "#d0dbe0", text: "#1f2d33", muted: "#73838b",
    accent: "#247b74", accentSolid: "#247b74", accentStrong: "#1b655f",
    hover: "#f0f5f4", selected: "#f1f8f6", accentSoft: "#e8f3f1", accentBorder: "#b9dcd6",
  };
}

/** 所有 WebView 复用相同主题变量；system 保留旧配置中的颜色模式。 */
export function applyTheme(settings: Settings, systemDark = window.matchMedia("(prefers-color-scheme: dark)").matches) {
  const root = document.documentElement;
  const dark = isDarkTheme(settings, systemDark);
  const preset = settings.themePreset ?? "system";
  const tokens = themeTokens(preset, dark);
  root.dataset.theme = dark ? "dark" : "light";
  root.dataset.themePreset = preset;
  root.dataset.reducedMotion = String(settings.reducedMotion);
  root.style.colorScheme = dark ? "dark" : "light";
  const variables: Record<string, string> = {
    bg: tokens.surface, surface: tokens.surface, sidebar: tokens.sidebar, panel: tokens.panel,
    "panel-soft": tokens.panelSoft, text: tokens.text, muted: tokens.muted, line: tokens.line,
    "line-strong": tokens.border, hover: tokens.hover, selected: tokens.selected,
    accent: tokens.accent, "accent-solid": tokens.accentSolid, "accent-strong": tokens.accentStrong,
    "accent-soft": tokens.accentSoft, "accent-border": tokens.accentBorder,
    glow: preset === "colorful"
      ? "radial-gradient(ellipse at 0 0, #f2cde54d, transparent 50%), radial-gradient(ellipse at 100% 0, #c1dff266, transparent 55%)"
      : "none",
  };
  for (const [name, value] of Object.entries(variables)) root.style.setProperty(`--${name}`, value);
  return { dark, tokens };
}
