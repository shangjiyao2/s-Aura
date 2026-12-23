import { create } from "zustand";

/** 画布交互状态（选择 / 拖拽 / 框选 / 菜单 / Toast / 重命名）。 */

export interface DragState {
  ids: string[];
  fromFence: string;
  x: number;
  y: number;
  dropTarget: string | null;
}

export interface MarqueeState {
  /** null = 桌面空白处画框新建栅栏；否则为栅栏内框选 */
  fenceId: string | null;
  x0: number;
  y0: number;
  x: number;
  y: number;
}

export interface CtxMenuState {
  fenceId: string;
  x: number;
  y: number;
}

export interface ToastState {
  msg: string;
  undoLabel?: string;
  onUndo?: () => void;
}

interface UiState {
  selection: { fenceId: string | null; ids: string[] };
  drag: DragState | null;
  marquee: MarqueeState | null;
  menu: CtxMenuState | null;
  toast: ToastState | null;
  renamingFence: string | null;
  renamingItem: string | null;
  /** 外部文件拖入时悬停的目标栅栏 */
  extDropFence: string | null;

  setSelection: (fenceId: string | null, ids: string[]) => void;
  clearSelection: () => void;
  setDrag: (d: DragState | null) => void;
  setMarquee: (m: MarqueeState | null) => void;
  setMenu: (m: CtxMenuState | null) => void;
  setExtDropFence: (id: string | null) => void;
  showToast: (t: ToastState, timeoutMs?: number) => void;
  dismissToast: () => void;
  setRenamingFence: (id: string | null) => void;
  setRenamingItem: (id: string | null) => void;
  /** 是否需要整窗交互（拖拽/框选/菜单/Toast 存在时不能穿透） */
  needsFullInteraction: () => boolean;
}

let toastTimer: number | undefined;

export const useUiStore = create<UiState>((set, get) => ({
  selection: { fenceId: null, ids: [] },
  drag: null,
  marquee: null,
  menu: null,
  toast: null,
  renamingFence: null,
  renamingItem: null,
  extDropFence: null,

  setSelection: (fenceId, ids) => set({ selection: { fenceId, ids } }),
  clearSelection: () => set({ selection: { fenceId: null, ids: [] } }),
  setDrag: (drag) => set({ drag }),
  setMarquee: (marquee) => set({ marquee }),
  setMenu: (menu) => set({ menu }),
  setExtDropFence: (extDropFence) => set({ extDropFence }),

  showToast: (toast, timeoutMs = 5000) => {
    window.clearTimeout(toastTimer);
    set({ toast });
    toastTimer = window.setTimeout(() => set({ toast: null }), timeoutMs);
  },
  dismissToast: () => {
    window.clearTimeout(toastTimer);
    set({ toast: null });
  },

  setRenamingFence: (renamingFence) => set({ renamingFence }),
  setRenamingItem: (renamingItem) => set({ renamingItem }),

  needsFullInteraction: () => {
    const s = get();
    return Boolean(s.drag || s.marquee || s.menu || s.toast);
  },
}));
