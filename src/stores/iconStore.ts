import { create } from "zustand";
import { getIcon, listDesktopItems } from "@/ipc";
import type { DesktopItem, DesktopItemsChanged } from "@/ipc/types";
import { IconCache, iconRequestKey, acceptsIconResult } from "./iconCache";

/** 桌面项数据与图标位图缓存。 */
interface IconState {
  items: Record<string, DesktopItem>;
  icons: Record<string, string>;
  iconKeys: Record<string, string>;
  /** 最近新增（飞入动画用），1.2s 后自动清除 */
  freshIds: Set<string>;
  load: () => Promise<DesktopItem[]>;
  applyChange: (change: DesktopItemsChanged) => {
    addedIds: string[];
    removedIds: string[];
  };
  fetchIcon: (id: string, size: number) => Promise<void>;
}

const wanted = new Map<string, string>();
const cache = new IconCache(getIcon, (key) => {
  useIconStore.setState((state) => {
    const icons = { ...state.icons }; const iconKeys = { ...state.iconKeys };
    for (const id of Object.keys(iconKeys)) if (iconKeys[id] === key) { delete icons[id]; delete iconKeys[id]; }
    return { icons, iconKeys };
  });
});
let loadGeneration = 0;

export const useIconStore = create<IconState>((set, get) => ({
  items: {},
  icons: {},
  iconKeys: {},
  freshIds: new Set(),

  load: async () => {
    const generation = ++loadGeneration;
    const list = await listDesktopItems();
    if (generation !== loadGeneration) return Object.values(get().items);
    const items: Record<string, DesktopItem> = {};
    for (const it of list) items[it.id] = it;
    const icons = { ...get().icons }; const iconKeys = { ...get().iconKeys };
    for (const id of Object.keys(get().items)) {
      if (!items[id] || items[id].version !== get().items[id].version) {
        cache.invalidate(id); wanted.delete(id); delete iconKeys[id];
        if (!items[id]) delete icons[id];
      }
    }
    set({ items, icons, iconKeys });
    return list;
  },

  applyChange: (change) => {
    loadGeneration += 1;
    const items = { ...get().items };
    const icons = { ...get().icons }; const iconKeys = { ...get().iconKeys };
    const addedIds: string[] = [];
    for (const id of change.removed) {
      delete items[id]; delete icons[id]; delete iconKeys[id]; wanted.delete(id); cache.invalidate(id);
    }
    for (const rename of change.renamed) {
      const oldIcon = icons[rename.id];
      delete items[rename.id]; delete icons[rename.id]; delete iconKeys[rename.id];
      cache.invalidate(rename.id); wanted.delete(rename.id);
      items[rename.item.id] = rename.item;
      if (oldIcon) icons[rename.item.id] = oldIcon;
      delete iconKeys[rename.item.id]; wanted.delete(rename.item.id);
    }
    for (const it of change.added) {
      if (!items[it.id]) addedIds.push(it.id);
      if (items[it.id]?.version !== it.version) {
        cache.invalidate(it.id); wanted.delete(it.id); delete iconKeys[it.id];
      }
      items[it.id] = it;
    }
    const fresh = new Set(get().freshIds);
    addedIds.forEach((id) => fresh.add(id));
    for (const id of change.removed) fresh.delete(id);
    set({ items, icons, iconKeys, freshIds: fresh });
    if (addedIds.length) {
      setTimeout(() => {
        const cur = new Set(useIconStore.getState().freshIds);
        addedIds.forEach((id) => cur.delete(id));
        set({ freshIds: cur });
      }, 1200);
    }
    return {
      addedIds,
      removedIds: change.removed,
    };
  },

  fetchIcon: async (id, size) => {
    const item = get().items[id];
    if (!item) return;
    const key = iconRequestKey(id, item.version, size);
    wanted.set(id, key);
    if (get().iconKeys[id] === key) return;
    const data = await cache.request(id, item.version, size);
    if (!acceptsIconResult(get().items[id]?.version, item.version, wanted.get(id), key, Boolean(get().items[id]))) return;
    set((state) => {
      const icons = { ...state.icons, [id]: data }; const iconKeys = { ...state.iconKeys, [id]: key };
      // 展示引用也必须有界，不能让模型继续固定住已淘汰的图片。
      let bytes = Object.values(icons).reduce((total, value) => total + value.length * 2, 0);
      for (const oldest of Object.keys(icons)) {
        if (Object.keys(icons).length <= 128 && bytes <= 16 * 1024 * 1024) break;
        if (oldest === id) continue;
        bytes -= icons[oldest].length * 2; delete icons[oldest]; delete iconKeys[oldest];
      }
      return { icons, iconKeys };
    });
  },
}));
