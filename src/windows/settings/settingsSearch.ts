export type SettingsSection = "general" | "desktop" | "search" | "gestures" | "appearance" | "about";
export type DesktopSection = "behavior" | "rules" | "appearance";

export interface SettingsSearchEntry {
  id: string;
  section: SettingsSection;
  desktopSection?: DesktopSection;
  label: string;
  hint: string;
  current: string;
}

export interface SettingsSearchDefinition {
  id: string;
  section: SettingsSection;
  desktopSection?: DesktopSection;
  labelKey: string;
  hintKey?: string;
}

export const SETTINGS_SEARCH_DEFINITIONS: SettingsSearchDefinition[] = [
  { id: "language", section: "general", labelKey: "settings.language", hintKey: "settings.languageHint" },
  { id: "autostart", section: "general", labelKey: "settings.autostart", hintKey: "settings.autostartHint" },
  { id: "desktopEnabled", section: "general", labelKey: "settings.desktop", hintKey: "settings.desktopEnabledHint" },
  { id: "searchEnabled", section: "general", labelKey: "settings.search", hintKey: "settings.searchEnabledHint" },
  { id: "autoArrange", section: "desktop", desktopSection: "behavior", labelKey: "settings.autoArrange", hintKey: "settings.autoArrangeHint" },
  { id: "manageSystemIcons", section: "desktop", desktopSection: "behavior", labelKey: "settings.manageSystemIcons", hintKey: "settings.manageSystemIconsHint" },
  { id: "organization", section: "desktop", desktopSection: "behavior", labelKey: "settings.organizationTitle", hintKey: "settings.organizationHint" },
  { id: "physical-archive", section: "desktop", desktopSection: "behavior", labelKey: "settings.archive.title", hintKey: "settings.archive.hint" },
  { id: "rules", section: "desktop", desktopSection: "rules", labelKey: "settings.rules", hintKey: "settings.rulesHint" },
  { id: "style", section: "desktop", desktopSection: "appearance", labelKey: "settings.style", hintKey: "settings.styleHint" },
  { id: "opacity", section: "desktop", desktopSection: "appearance", labelKey: "settings.opacity", hintKey: "settings.opacityHint" },
  { id: "iconSize", section: "desktop", desktopSection: "appearance", labelKey: "settings.iconSize", hintKey: "settings.iconSizeHint" },
  { id: "snapGrid", section: "desktop", desktopSection: "appearance", labelKey: "settings.snapGrid", hintKey: "settings.snapGridHint" },
  { id: "edgeDock", section: "desktop", desktopSection: "appearance", labelKey: "settings.edgeDock", hintKey: "settings.edgeDockHint" },
  { id: "dockStyle", section: "desktop", desktopSection: "appearance", labelKey: "settings.dockStyle" },
  { id: "theme", section: "appearance", labelKey: "settings.themesSection", hintKey: "settings.themesHint" },
  { id: "reducedMotion", section: "appearance", labelKey: "settings.reducedMotion", hintKey: "settings.reducedMotionHint" },
  { id: "searchShortcut", section: "search", labelKey: "settings.searchShortcutSection", hintKey: "settings.searchShortcutHint" },
  { id: "searchKeyboardHelp", section: "search", labelKey: "settings.searchKeyboardHelp", hintKey: "settings.shortcutRecordHint" },
  { id: "searchScope", section: "search", labelKey: "settings.searchDefaultScope", hintKey: "settings.searchScopeHint" },
  { id: "searchHistory", section: "search", labelKey: "settings.searchHistory" },
  { id: "searchApps", section: "search", labelKey: "settings.searchAppsSection", hintKey: "settings.searchAppsHint" },
  { id: "gestures", section: "gestures", labelKey: "settings.gesturesTitle", hintKey: "settings.gesturesHint" },
  { id: "updateCheck", section: "about", labelKey: "settings.checkUpdate", hintKey: "settings.updateCheckHint" },
  { id: "autoCheckUpdate", section: "about", labelKey: "settings.autoCheckUpdate" },
  { id: "updateSource", section: "about", labelKey: "settings.updateSource", hintKey: "settings.updateSourceHint" },
];

const normalized = (value: string) => value.normalize("NFKC").toLocaleLowerCase().trim();

/** All tokens must match the setting's title, hint or saved value. */
export function filterSettingsEntries(entries: SettingsSearchEntry[], query: string): SettingsSearchEntry[] {
  const terms = normalized(query).split(/\s+/).filter(Boolean);
  if (!terms.length) return [];
  return entries.filter((entry) => {
    const searchable = normalized([entry.label, entry.hint, entry.current].join(" "));
    return terms.every((term) => searchable.includes(term));
  });
}

export function organizationItemLabel(id: string): string {
  const parts = id.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] || id;
}

export const organizationGroupKey = (group: { monitor: string; fenceId: string }) =>
  JSON.stringify([group.monitor, group.fenceId]);

/** Unchecked destinations keep their items' current ownership on the backend. */
export function organizationExcludedIds(
  groups: { monitor: string; fenceId: string; itemIds: string[] }[],
  included: ReadonlySet<string>,
): string[] {
  return [...new Set(groups.filter((group) => !included.has(organizationGroupKey(group))).flatMap((group) => group.itemIds))];
}
