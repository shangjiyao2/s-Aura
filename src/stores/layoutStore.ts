import { create } from "zustand";
import i18n from "@/i18n";
import {
  listMonitors,
  loadLayout,
  renameItem as renameDesktopItem,
  saveMonitorLayout,
} from "@/ipc";
import type { DesktopItem, FenceConfig, Layout, MonitorInfo, Rule } from "@/ipc/types";
import { matchRule, resolveFenceTitle } from "@/rules/engine";
import { useIconStore } from "./iconStore";
import { useUiStore } from "./uiStore";

const uuid = () => crypto.randomUUID();

export interface RectPx {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const MIN_W = 160;
export const MIN_H = 120;
export const TITLEBAR_H = 28;
const GRID = 10;
const EDGE_SNAP = 12;
const INIT_SAVE_ATTEMPTS = 6;

interface LayoutState {
  fingerprint: string | null;
  isPrimary: boolean;
  winW: number;
  winH: number;
  fences: FenceConfig[];
  unassignedFenceId: string | null;
  snapGrid: boolean;
  ready: boolean;
  /** 初始化清退仅提交一次；运行期保持空，避免清退重新上线的分区。 */
  retireFps: string[];

  init: (
    monitor: MonitorInfo | null,
    allItems: DesktopItem[],
    rules: Rule[],
  ) => Promise<void>;
  fenceRect: (f: FenceConfig) => RectPx;
  createFence: (rect: RectPx, items?: string[]) => string;
  renameFence: (id: string, title: string) => void;
  deleteFence: (id: string) => void;
  moveFence: (id: string, x: number, y: number) => void;
  resizeFence: (id: string, rect: RectPx) => void;
  toggleCollapse: (id: string) => void;
  setViewMode: (id: string, viewMode: "icons" | "tiles" | "details") => void;
  externalRenames: (renamed: { id: string; item: DesktopItem }[]) => Promise<void>;
  assignItems: (ids: string[], target: string, index?: number) => void;
  renameItem: (id: string, newName: string) => Promise<void>;
  handleItemsChanged: (removedIds: string[], rules: Rule[]) => Promise<void>;
  /** 一键整理（T4-2）：全部图标按规则重新归栏。 */
  arrangeAll: (items: DesktopItem[], rules: Rule[]) => Promise<void>;
  restoreFences: (fences: FenceConfig[], unassignedFenceId: string | null) => void;
}

let saveTimer: number | undefined;
let initPromise: Promise<void> | undefined;
let saveQueue = Promise.resolve();
let reconcileQueue = Promise.resolve();
let latestRules: Rule[] = [];
const pendingRenames = new Map<string, {
  predictedId: string;
  reserveTarget: boolean;
  task: Promise<void>;
}>();
const externalAliases = new Map<string, string>();

function pendingTargets(): Set<string> {
  return new Set([...pendingRenames.values()]
    .filter((rename) => rename.reserveTarget)
    .map((rename) => rename.predictedId));
}

/** 读取失败不是空布局；任何迁移/全局认领都必须先取得权威快照。 */
async function readLayout(): Promise<Layout> {
  const layout = await loadLayout();
  if (
    !layout || !layout.monitors || typeof layout.monitors !== "object" ||
    Array.isArray(layout.monitors) ||
    Object.values(layout.monitors).some((section) =>
      !section || !Array.isArray(section.fences) || section.fences.some((f) =>
        !f || typeof f.id !== "string" || !Array.isArray(f.items),
      ),
    )
  ) {
    throw new Error("Invalid layout snapshot");
  }
  return layout;
}

function foreignClaims(layout: Layout, fingerprint: string | null): Set<string> {
  const claimed = new Set<string>();
  for (const [fp, section] of Object.entries(layout.monitors)) {
    if (fp !== fingerprint) {
      for (const fence of section.fences) fence.items.forEach((id) => {
        const visited = new Set<string>();
        while (externalAliases.has(id) && !visited.has(id)) { visited.add(id); id = externalAliases.get(id)!; }
        claimed.add(id);
      });
    }
  }
  return claimed;
}

/** 旧 FB-01 的主屏重复认领：在线副屏优先，副屏间按指纹稳定排序。 */
function startupOwners(layout: Layout, monitors: MonitorInfo[]): Map<string, string> {
  const online = new Map(monitors.map((monitor) => [monitor.fingerprint, monitor.isPrimary]));
  const partitions = Object.entries(layout.monitors)
    .filter(([fp]) => online.has(fp))
    .sort(([a], [b]) => Number(online.get(a)) - Number(online.get(b)) ||
      (a < b ? -1 : a > b ? 1 : 0));
  const owners = new Map<string, string>();
  for (const [fp, partition] of partitions) {
    for (const fence of partition.fences) {
      for (const id of fence.items) if (!owners.has(id)) owners.set(id, fp);
    }
  }
  return owners;
}

function isInitializationConflict(error: unknown): boolean {
  const message = String(error);
  return [
    "desktop item already has another fence:",
    "fence already belongs to a monitor:",
    "default fence no longer exists; reload layout before saving",
    "cannot retire an online monitor layout",
  ].some((conflict) => message.includes(conflict));
}

/** 默认目标必须是有效普通栏；创建替代栏时不继承传送门/贴边属性。 */
function ensureUnassigned(
  fences: FenceConfig[],
  unassignedFenceId: string | null,
  previous?: FenceConfig,
): { fences: FenceConfig[]; unassignedFenceId: string } {
  const current = fences.find((f) => f.id === unassignedFenceId && !f.portalPath);
  if (current) return { fences, unassignedFenceId: current.id };
  const replacement: FenceConfig = {
    id: uuid(),
    title: i18n.t("fence.unassigned"),
    anchor: previous?.anchor ?? { xPct: 0.66, yPct: 0.08 },
    size: previous?.size ?? { w: 420, h: 380 },
    collapsed: false,
    items: [],
  };
  return { fences: [...fences, replacement], unassignedFenceId: replacement.id };
}

function persist(state: LayoutState, immediate = false): Promise<void> {
  if (!state.fingerprint || !state.ready) return Promise.resolve();
  window.clearTimeout(saveTimer);
  const { fingerprint, fences, unassignedFenceId, isPrimary } = state;
  const doSave = () => {
    const task = saveQueue.then(async () => {
      // 副屏只写自己的栏，不能用缓存的默认 ID 覆盖主屏删除/撤销后的新 ID。
      const defaultId = isPrimary ? unassignedFenceId : (await readLayout()).unassignedFenceId;
      await saveMonitorLayout(fingerprint, { fences }, defaultId, []);
    });
    saveQueue = task.catch(() => undefined);
    return task;
  };
  if (immediate) return doSave();
  saveTimer = window.setTimeout(() => {
    void doSave().catch((error) => console.error("fence layout save failed", error));
  }, 500);
  return Promise.resolve();
}

/** 串行重读全局归属；异步读取后由调用方读取最新本地状态，而非覆盖旧快照。 */
function reconcile(update: (layout: Layout) => void): Promise<void> {
  const task = reconcileQueue.then(async () => {
    for (let attempt = 0; attempt < 2; attempt++) {
      const layout = await readLayout();
      update(layout);
      try {
        await persist(useLayoutStore.getState(), true);
        return;
      } catch (error) {
        // 后端拒绝并发提交时只重试一次，重读后再计算，不能重放陈旧分区。
        if (attempt === 1) throw error;
      }
    }
  });
  reconcileQueue = task.catch(() => undefined);
  return task;
}

const snap = (v: number, enabled: boolean) =>
  enabled ? Math.round(v / GRID) * GRID : v;

export const useLayoutStore = create<LayoutState>((set, get) => ({
  fingerprint: null,
  isPrimary: true,
  winW: window.innerWidth,
  winH: window.innerHeight,
  fences: [],
  unassignedFenceId: null,
  snapGrid: true,
  ready: false,
  retireFps: [],

  init: (monitor, allItems, rules) => {
    if (get().ready) return Promise.resolve();
    if (initPromise) return initPromise;
    initPromise = (async () => {
      if (!monitor?.fingerprint) throw new Error("Monitor identity is unavailable");
      for (let attempt = 0; attempt < INIT_SAVE_ATTEMPTS; attempt++) {
        const items = attempt === 0 ? allItems : await useIconStore.getState().load();
        const allItemIds = items.map((i) => i.id);
        const winW = window.innerWidth;
        const winH = window.innerHeight;
        const { fingerprint, isPrimary } = monitor;
        const [layout, monitors] = await Promise.all([readLayout(), listMonitors()]);
        if (!Array.isArray(monitors) || !monitors.some((m) =>
          m.fingerprint === fingerprint && m.isPrimary === isPrimary,
        )) {
          throw new Error("Monitor authority changed; retry initialization");
        }
        let fences = layout.monitors[fingerprint]?.fences ?? [];
        let unassignedId = layout?.unassignedFenceId ?? null;
        const retireFps: string[] = [];

        // 孤儿分区收养（T4-4 / P0-7）：布局中不属于任何在线显示器的分区
        // （显示器断开、RDP 改名等），由主屏收养其全部栅栏并清退旧分区。
        if (isPrimary && layout) {
          const online = new Set(monitors.map((m) => m.fingerprint));
          for (const [fp, section] of Object.entries(layout.monitors)) {
            if (!online.has(fp)) {
              fences = [...fences, ...section.fences];
              retireFps.push(fp);
            }
          }
          if (retireFps.length) {
            console.warn("adopted orphan monitor sections:", retireFps);
          }
        }

        // 先释放本屏的旧重复认领，保留胜出屏的有效分组；不通过清空胜出项绕过守卫。
        const owners = startupOwners(layout, monitors);
        fences = fences.map((f) => ({
          ...f,
          items: f.items.filter((id) => !owners.has(id) || owners.get(id) === fingerprint),
        }));

        // 全局已归属的 id 集合（跨显示器）
        const claimed = new Set<string>();
        if (layout) {
          for (const m of Object.values(layout.monitors)) {
            for (const f of m.fences) f.items.forEach((i) => claimed.add(i));
          }
        }
        const unclaimed = allItemIds.filter((id) => !claimed.has(id));
        const hadLayout =
          layout !== null && Object.keys(layout.monitors ?? {}).length > 0;

        // 主屏负责"未分组"栅栏：不存在则创建（含 id 失效的自愈），
        // 未归属项：老用户按规则对账归位（补漏掉的事件），全新首装全进未分组
        if (isPrimary) {
          const ensured = ensureUnassigned(fences, unassignedId);
          fences = ensured.fences;
          unassignedId = ensured.unassignedFenceId;
          if (unclaimed.length) {
            const strays = items.filter((i) => unclaimed.includes(i.id));
            if (hadLayout) {
              fences = placeByRules(fences, strays, rules, {
                unassignedFenceId: unassignedId,
                winW,
                winH,
              });
            } else {
              fences = fences.map((f) =>
                f.id === unassignedId
                  ? { ...f, items: [...f.items, ...unclaimed] }
                  : f,
              );
            }
          }
        }
        // 清理已不存在的 item id
        const valid = new Set(allItemIds);
        fences = fences.map((f) => ({
          ...f,
          items: f.items.filter((i) => valid.has(i)),
        }));

        // 自愈去重（历史重复收养/并发 init 的残留）：
        // 1) 栅栏按 id 去重；2) 图标只归属一个栅栏（未分组栅栏优先认领）；
        // 3) 丢弃与他栏同名且已被清空的冗余栅栏（保留未分组指向的那只）
        const seenFence = new Set<string>();
        fences = fences.filter((f) => {
          if (seenFence.has(f.id)) return false;
          seenFence.add(f.id);
          return true;
        });
        {
          const claimOrder = [...fences].sort(
            (a, b) =>
              (a.id === unassignedId ? -1 : 0) - (b.id === unassignedId ? -1 : 0),
          );
          const seenItem = new Set<string>();
          const claimedItems = new Map<string, string[]>();
          for (const f of claimOrder) {
            claimedItems.set(
              f.id,
              f.items.filter((i) => {
                if (seenItem.has(i)) return false;
                seenItem.add(i);
                return true;
              }),
            );
          }
          fences = fences.map((f) => ({ ...f, items: claimedItems.get(f.id) ?? [] }));
          const titleCount = new Map<string, number>();
          fences.forEach((f) =>
            titleCount.set(f.title, (titleCount.get(f.title) ?? 0) + 1),
          );
          fences = fences.filter(
            (f) =>
              f.items.length > 0 ||
              f.id === unassignedId ||
              // v1.2 传送门栏 items 恒空，回退层不得当空壳清理（配置数据保护）
              f.portalPath != null ||
              (titleCount.get(f.title) ?? 0) <= 1,
          );
        }

        // 读取全部成功后才允许一次性迁移落盘；保存失败不发布 ready，可重新初始化。
        try {
          await saveMonitorLayout(fingerprint, { fences }, unassignedId, retireFps);
        } catch (error) {
          if (attempt + 1 === INIT_SAVE_ATTEMPTS || !isInitializationConflict(error)) throw error;
          // 胜出屏可能先提交，被尚未释放旧认领的屏幕阻挡；延迟后重读全部权威数据。
          await new Promise<void>((resolve) => window.setTimeout(resolve, 100 * 2 ** attempt));
          continue;
        }
        // 副屏载荷中的旧默认 ID 会被后端忽略，不能把提交值当作当前全局身份。
        if (!isPrimary) unassignedId = (await readLayout()).unassignedFenceId;
        latestRules = rules;
        set({
          fingerprint,
          isPrimary,
          winW,
          winH,
          fences,
          unassignedFenceId: unassignedId,
          retireFps: [],
          ready: true,
        });
        return;
      }
    })().finally(() => { initPromise = undefined; });
    return initPromise;
  },

  fenceRect: (f) => {
    const s = get();
    return {
      x: f.anchor.xPct * s.winW,
      y: f.anchor.yPct * s.winH,
      w: f.size.w,
      h: f.collapsed ? TITLEBAR_H : f.size.h,
    };
  },

  createFence: (rect, items = []) => {
    const s = get();
    const id = uuid();
    const f: FenceConfig = {
      id,
      title: i18n.t("fence.newFenceDefaultName"),
      anchor: {
        xPct: Math.max(0, Math.min(rect.x, s.winW - rect.w)) / s.winW,
        yPct: Math.max(0, Math.min(rect.y, s.winH - rect.h)) / s.winH,
      },
      size: { w: Math.max(MIN_W, rect.w), h: Math.max(MIN_H, rect.h) },
      collapsed: false,
      items,
    };
    // 从其他栅栏移除这些 items
    const fences = s.fences.map((x) => ({
      ...x,
      items: x.items.filter((i) => !items.includes(i)),
    }));
    set({ fences: [...fences, f] });
    persist(get());
    return id;
  },

  renameFence: (id, title) => {
    set((s) => ({
      fences: s.fences.map((f) => (f.id === id ? { ...f, title } : f)),
    }));
    persist(get());
  },

  deleteFence: (id) => {
    const s = get();
    const target = s.fences.find((f) => f.id === id);
    if (!target) return;
    let fences = s.fences.filter((f) => f.id !== id);
    let unassignedId = s.unassignedFenceId;
    if (s.isPrimary || target.items.length) {
      // 副屏删除栏只新建/复用本地接收栏，不抢占全局默认栏的指针。
      const localId = s.isPrimary ? unassignedId : fences.find((f) =>
        !f.portalPath && (f.id === unassignedId || f.title === i18n.t("fence.unassigned")),
      )?.id ?? null;
      const ensured = ensureUnassigned(fences, localId, target);
      fences = ensured.fences.map((f) => f.id === ensured.unassignedFenceId
        ? { ...f, items: [...new Set([...f.items, ...target.items])] }
        : f,
      );
      if (s.isPrimary) unassignedId = ensured.unassignedFenceId;
    }
    set({ fences, unassignedFenceId: unassignedId });
    void persist(get());
  },

  moveFence: (id, x, y) => {
    const s = get();
    const f = s.fences.find((f) => f.id === id);
    if (!f) return;
    const h = f.collapsed ? TITLEBAR_H : f.size.h;
    let nx = snap(x, s.snapGrid);
    let ny = snap(y, s.snapGrid);
    if (nx < EDGE_SNAP) nx = 0;
    if (ny < EDGE_SNAP) ny = 0;
    if (s.winW - (nx + f.size.w) < EDGE_SNAP) nx = s.winW - f.size.w;
    if (s.winH - (ny + h) < EDGE_SNAP) ny = s.winH - h;
    nx = Math.max(0, Math.min(nx, s.winW - f.size.w));
    ny = Math.max(0, Math.min(ny, s.winH - h));
    set({
      fences: s.fences.map((x0) =>
        x0.id === id
          ? { ...x0, anchor: { xPct: nx / s.winW, yPct: ny / s.winH } }
          : x0,
      ),
    });
    persist(get());
  },

  resizeFence: (id, rect) => {
    const s = get();
    const w = Math.max(MIN_W, snap(rect.w, s.snapGrid));
    const h = Math.max(MIN_H, snap(rect.h, s.snapGrid));
    const x = Math.max(0, Math.min(snap(rect.x, s.snapGrid), s.winW - w));
    const y = Math.max(0, Math.min(snap(rect.y, s.snapGrid), s.winH - h));
    set({
      fences: s.fences.map((f) =>
        f.id === id
          ? {
              ...f,
              anchor: { xPct: x / s.winW, yPct: y / s.winH },
              size: { w, h },
            }
          : f,
      ),
    });
    persist(get());
  },

  toggleCollapse: (id) => {
    set((s) => ({
      fences: s.fences.map((f) =>
        f.id === id ? { ...f, collapsed: !f.collapsed } : f,
      ),
    }));
    persist(get());
  },

  setViewMode: (id, viewMode) => {
    set((state) => ({ fences: state.fences.map((fence) => fence.id === id ? { ...fence, viewMode } : fence) }));
    void persist(get());
  },

  externalRenames: (renamed) => {
    if (!renamed.length || !get().ready) return Promise.resolve();
    const aliases = new Map(renamed.map((entry) => [entry.id, entry.item.id]));
    for (const [old, next] of aliases) externalAliases.set(old, next);
    // 只保留最近的同步别名，不用展示元数据猜测文件身份。
    while (externalAliases.size > 256) externalAliases.delete(externalAliases.keys().next().value!);
    const ui = useUiStore.getState();
    if (ui.selection.ids.some((id) => aliases.has(id))) {
      ui.setSelection(ui.selection.fenceId, [...new Set(ui.selection.ids.map((id) => aliases.get(id) ?? id))]);
    }
    if (ui.renamingItem && aliases.has(ui.renamingItem)) ui.setRenamingItem(aliases.get(ui.renamingItem)!);
    return reconcile(() => {
      set((state) => ({ fences: state.fences.map((fence) => ({
        ...fence, items: [...new Set(fence.items.map((id) => aliases.get(id) ?? id))],
      })) }));
    });
  },

  assignItems: (ids, target, index) => {
    const s = get();
    let fences = s.fences.map((f) => ({
      ...f,
      items: f.items.filter((i) => !ids.includes(i)),
    }));
    fences = fences.map((f) => {
      if (f.id !== target) return f;
      const items = [...f.items];
      const at = index === undefined ? items.length : Math.min(index, items.length);
      items.splice(at, 0, ...ids);
      return { ...f, items };
    });
    set({ fences });
    persist(get());
  },

  renameItem: (id, newName) => {
    const inFlight = pendingRenames.get(id);
    if (inFlight) return inFlight.task;
    const item = useIconStore.getState().items[id];
    if (!item || item.kind === "virtual") return Promise.reject(new Error("Item cannot be renamed"));
    const predictedId = item.path.slice(0, item.path.lastIndexOf("\\") + 1) + newName;
    const pending = {
      predictedId,
      // 已存在的同名目标不是本次重命名的临时项，不能阻止它正常归位。
      reserveTarget: !useIconStore.getState().items[predictedId] &&
        !get().fences.some((f) => f.items.includes(predictedId)),
      task: Promise.resolve(),
    };
    pendingRenames.set(id, pending);
    pending.task = Promise.resolve().then(async () => {
      // 预测路径仅保留在途位置；只以 Shell 完成回执中的实际路径提交。
      const newId = await renameDesktopItem(id, newName);
      if (typeof newId !== "string" || !newId) {
        throw new Error("Rename completed without a target path");
      }
      const actualName = newId.slice(Math.max(newId.lastIndexOf("\\"), newId.lastIndexOf("/")) + 1);
      if (!actualName) throw new Error("Rename completed without a target name");
      const s = get();
      let fences = s.fences;
      let target = fences.find((f) => f.items.includes(id));
      let defaultId = s.unassignedFenceId;
      if (!target) {
        target = fences.find((f) => f.items.includes(newId));
        if (!target) {
          const ensured = ensureUnassigned(fences, s.isPrimary ? defaultId : null);
          fences = ensured.fences;
          target = fences.find((f) => f.id === ensured.unassignedFenceId)!;
          if (s.isPrimary) defaultId = ensured.unassignedFenceId;
        }
      }
      const targetId = target.id;
      const oldIndex = target.items.indexOf(id);
      const at = oldIndex < 0
        ? target.items.length
        : target.items.slice(0, oldIndex).filter((it) => it !== newId).length;
      fences = fences.map((f) => {
        const items = f.items.filter((it) => it !== id && it !== newId);
        if (f.id === targetId) items.splice(Math.min(at, items.length), 0, newId);
        return { ...f, items };
      });
      const hiddenExt = item.ext && item.kind !== "folder" &&
        !item.displayName.toLowerCase().endsWith("." + item.ext);
      const dot = actualName.lastIndexOf(".");
      const extension = item.kind === "folder" || dot <= 0
        ? ""
        : actualName.slice(dot + 1).toLowerCase();
      useIconStore.setState((icons) => {
        const items = { ...icons.items };
        delete items[id];
        items[newId] = icons.items[newId] ?? {
          ...item, id: newId, path: newId,
          displayName: hiddenExt && extension ? actualName.slice(0, -(extension.length + 1)) : actualName,
          ext: extension,
        };
        return { items };
      });
      set({ fences, unassignedFenceId: defaultId });
      const ui = useUiStore.getState();
      if (ui.selection.ids.includes(id)) {
        ui.setSelection(targetId, ui.selection.fenceId === targetId
          ? ui.selection.ids.map((selected) => selected === id ? newId : selected)
          : [newId],
        );
      }
      void persist(get());
    }).finally(() => {
      pendingRenames.delete(id);
      const items = useIconStore.getState().items;
      const s = get();
      // 失败前已收到真实删除事件时，释放暂存的旧 ID，不能永久保留占位归属。
      if (!items[id] && s.fences.some((f) => f.items.includes(id))) {
        set({ fences: s.fences.map((f) => ({ ...f, items: f.items.filter((it) => it !== id) })) });
        const ui = useUiStore.getState();
        if (ui.selection.ids.includes(id)) {
          ui.setSelection(ui.selection.fenceId, ui.selection.ids.filter((selected) => selected !== id));
        }
        void persist(get());
      }
      // 冲突文件可能是在请求期间新增的；失败后解除保留并按最新规则重新对账。
      if (pending.reserveTarget && items[predictedId] && !get().fences.some((f) => f.items.includes(predictedId))) {
        void get().handleItemsChanged([], latestRules).catch((error) =>
          console.error("fence rename reconciliation failed", error),
        );
      }
    });
    return pending.task;
  },

  handleItemsChanged: (removedIds, rules) => {
    latestRules = rules;
    if (!get().ready) return Promise.resolve();
    return reconcile((layout) => {
      const s = get();
      const items = useIconStore.getState().items;
      const removed = new Set(removedIds);
      const foreign = foreignClaims(layout, s.fingerprint);
      let fences = s.fences.map((f) => ({
        ...f,
        items: f.items.filter((id) =>
          (!removed.has(id) || Boolean(items[id]) || pendingRenames.has(id)) &&
          (!s.isPrimary || !foreign.has(id)),
        ),
      }));
      let unassignedId = s.isPrimary ? s.unassignedFenceId : layout.unassignedFenceId;
      if (s.isPrimary) {
        const ensured = ensureUnassigned(fences, unassignedId);
        fences = ensured.fences;
        unassignedId = ensured.unassignedFenceId;
        const claimed = new Set([...foreign, ...fences.flatMap((f) => f.items)]);
        pendingTargets().forEach((id) => claimed.add(id));
        const strays = Object.values(items).filter((it) => !claimed.has(it.id));
        fences = placeByRules(fences, strays, rules, { ...s, unassignedFenceId: unassignedId });
      }
      set({ fences, unassignedFenceId: unassignedId });
    });
  },

  arrangeAll: (items, rules) => {
    latestRules = rules;
    if (!get().ready || !get().isPrimary) return Promise.resolve();
    return reconcile((layout) => {
      const s = get();
      const currentItems = useIconStore.getState().items;
      const foreign = foreignClaims(layout, s.fingerprint);
      const renamingTargets = pendingTargets();
      // 保留虚拟图标和在途重命名的归属；副屏拥有的项不参与主屏整理。
      const fences = s.fences.map((f) => ({
        ...f,
        items: f.items.filter((id) => !foreign.has(id) &&
          (currentItems[id]?.kind === "virtual" || pendingRenames.has(id) || renamingTargets.has(id)),
        ),
      }));
      const ensured = ensureUnassigned(fences, s.unassignedFenceId);
      const candidates = items.map((it) => currentItems[it.id]).filter((it) =>
        it && it.kind !== "virtual" && !foreign.has(it.id) &&
        !pendingRenames.has(it.id) && !renamingTargets.has(it.id),
      );
      set({
        fences: placeByRules(ensured.fences, candidates, rules, { ...s, unassignedFenceId: ensured.unassignedFenceId }),
        unassignedFenceId: ensured.unassignedFenceId,
      });
    });
  },

  restoreFences: (fences, unassignedFenceId) => {
    const s = get();
    set(s.isPrimary ? ensureUnassigned(fences, unassignedFenceId) : { fences });
    void persist(get());
  },
}));

/** 按规则把 items 归入对应标题的栅栏（不存在则级联新建）；未命中入未分组。 */
function placeByRules(
  fences: FenceConfig[],
  items: DesktopItem[],
  rules: Rule[],
  s: { unassignedFenceId: string | null; winW: number; winH: number },
): FenceConfig[] {
  let result = fences;
  let cascade = result.length;
  const ensureFence = (title: string): [FenceConfig[], string] => {
    const hit = result.find((f) => f.title === title);
    if (hit) return [result, hit.id];
    const f: FenceConfig = {
      id: crypto.randomUUID(),
      title,
      anchor: {
        xPct: Math.min(0.02 + cascade * 0.03, 0.6),
        yPct: Math.min(0.05 + cascade * 0.04, 0.5),
      },
      size: { w: 320, h: 260 },
      collapsed: false,
      items: [],
    };
    cascade += 1;
    return [[...result, f], f.id];
  };
  for (const item of items) {
    const rule = matchRule(item, rules);
    let targetId: string | null = null;
    if (rule) {
      const title = resolveFenceTitle(rule.targetFence);
      const [next, id] = ensureFence(title);
      result = next;
      targetId = id;
    } else if (
      s.unassignedFenceId &&
      result.some((f) => f.id === s.unassignedFenceId)
    ) {
      targetId = s.unassignedFenceId;
    }
    if (targetId) {
      result = result.map((f) =>
        f.id === targetId ? { ...f, items: [...f.items, item.id] } : f,
      );
    }
  }
  return result;
}
