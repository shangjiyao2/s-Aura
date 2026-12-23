import { create } from "zustand";
import type { Settings } from "@/ipc/types";
import { loadSettings, saveSettings } from "@/ipc";

export const DEFAULT_SETTINGS: Settings = {
  version: 1,
  language: "system",
  autostart: true,
  desktopEnabled: true,
  searchEnabled: true,
  themePreset: "system",
  autoArrange: false,
  manageSystemIcons: true,
  style: "acrylic",
  opacity: 0.42,
  themeMode: "system",
  iconSize: "medium",
  snapGrid: true,
  reducedMotion: false,
  onboarded: false,
  edgeDock: true,
  dockStyle: "slide",
  updateUrl: "",
  autoCheckUpdate: true,
  ignoredUpdateVersion: "",
  lastUpdateCheck: 0,
};

interface SettingsState {
  settings: Settings;
  loaded: boolean;
  load: () => Promise<void>;
  update: (patch: Partial<Settings>) => Promise<void>;
}

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: DEFAULT_SETTINGS,
  loaded: false,
  load: async () => {
    const settings = await loadSettings();
    set({ settings, loaded: true });
  },
  update: async (patch) => {
    const next = { ...get().settings, ...patch };
    set({ settings: next });
    await saveSettings(next);
  },
}));
