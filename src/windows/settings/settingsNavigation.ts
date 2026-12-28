export type SettingsNavigationMode = "minimal" | "compact" | "expanded";
export type SettingsTab = "general" | "desktop" | "search" | "appearance" | "about";

export const isSettingsTab = (value: string | null): value is SettingsTab =>
  ["general", "desktop", "search", "appearance", "about"].includes(value ?? "");

export function settingsNavigationMode(width: number): SettingsNavigationMode {
  return width < 640 ? "minimal" : width < 860 ? "compact" : "expanded";
}

/** Keyboard navigation moves focus without applying a setting or changing pages. */
export function settingsNavigationIndex(index: number, count: number, key: string): number | null {
  if (count <= 0) return null;
  if (key === "Home") return 0;
  if (key === "End") return count - 1;
  if (key === "ArrowDown" || key === "ArrowRight") return (index + 1 + count) % count;
  if (key === "ArrowUp" || key === "ArrowLeft") return (index - 1 + count) % count;
  return null;
}
