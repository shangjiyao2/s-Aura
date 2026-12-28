import React, { useCallback, useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  beginDragOut,
  deleteItems,
  foreignWindowAt,
  importFiles,
  launchItem,
  onFenceCreateDrag,
  setInteractiveRegions,
} from "@/ipc";
import { useIconStore } from "@/stores/iconStore";
import {
  MIN_H,
  MIN_W,
  TITLEBAR_H,
  useLayoutStore,
} from "@/stores/layoutStore";
import { useUiStore } from "@/stores/uiStore";
import { Fence } from "./Fence";

const DRAG_THRESHOLD = 5;
const DEFAULT_W = 320;
const DEFAULT_H = 260;

interface Props {
  iconSize: number;
}

/** 栅栏画布：一屏所有栅栏 + 全部交互（拖拽/框选/画框/菜单/键盘）。 */
export function FenceCanvas({ iconSize }: Props) {
  const { t } = useTranslation();
  const fences = useLayoutStore((s) => s.fences);
  const fenceRect = useLayoutStore((s) => s.fenceRect);
  const ui = useUiStore();
  const iconStore = useIconStore();

  // ---------- 点击穿透交互区上报 ----------
  const needsFull =
    ui.drag !== null || ui.marquee !== null || ui.menu !== null || ui.toast !== null;
  useEffect(() => {
    if (needsFull) {
      setInteractiveRegions([
        { x: 0, y: 0, w: window.innerWidth, h: window.innerHeight },
      ]).catch(() => undefined);
      return;
    }
    const rects = fences.map((f) => {
      const r = fenceRect(f);
      return { x: r.x, y: r.y, w: r.w, h: r.h };
    });
    setInteractiveRegions(rects).catch(() => undefined);
  }, [fences, needsFull, fenceRect]);

  // ---------- 图标拖拽 ----------
  const onIconMouseDown = useCallback(
    (e: React.MouseEvent, fenceId: string, id: string) => {
      if (e.button !== 0) return;
      e.preventDefault();
      const st = useUiStore.getState();
      let ids: string[];
      if (e.ctrlKey) {
        const cur = st.selection.fenceId === fenceId ? st.selection.ids : [];
        ids = cur.includes(id) ? cur.filter((i) => i !== id) : [...cur, id];
        st.setSelection(fenceId, ids);
        return; // ctrl 点选不启动拖拽
      }
      if (e.shiftKey && st.selection.fenceId === fenceId && st.selection.ids.length) {
        const items = useLayoutStore
          .getState()
          .fences.find((f) => f.id === fenceId)!.items;
        const a = items.indexOf(st.selection.ids[0]);
        const b = items.indexOf(id);
        ids = items.slice(Math.min(a, b), Math.max(a, b) + 1);
        st.setSelection(fenceId, ids);
        return;
      }
      const cur = st.selection.fenceId === fenceId ? st.selection.ids : [];
      ids = cur.includes(id) ? cur : [id];
      st.setSelection(fenceId, ids);

      const startX = e.clientX;
      const startY = e.clientY;
      let started = false;
      let handedOff = false;
      let lastForeignCheck = 0;

      const cleanup = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };

      const onMove = (ev: MouseEvent) => {
        if (handedOff) return;
        if (
          !started &&
          Math.hypot(ev.clientX - startX, ev.clientY - startY) < DRAG_THRESHOLD
        ) {
          return;
        }
        started = true;
        const layout = useLayoutStore.getState();
        // 目标栅栏：后渲染者在上，倒序命中
        let target: string | null = null;
        for (let i = layout.fences.length - 1; i >= 0; i--) {
          const f = layout.fences[i];
          const r = layout.fenceRect(f);
          if (
            ev.clientX >= r.x &&
            ev.clientX <= r.x + r.w &&
            ev.clientY >= r.y &&
            ev.clientY <= r.y + r.h &&
            !f.collapsed
          ) {
            target = f.id;
            break;
          }
        }
        useUiStore.getState().setDrag({
          ids,
          fromFence: fenceId,
          x: ev.clientX,
          y: ev.clientY,
          dropTarget: target,
        });
        // OLE 移交判定（T3-7）：光标悬于外部窗口（资源管理器等）上方时，
        // 取消内部拖拽，改由系统级拖拽接管
        if (!target && Date.now() - lastForeignCheck > 150) {
          lastForeignCheck = Date.now();
          const cx = ev.clientX;
          const cy = ev.clientY;
          foreignWindowAt(cx, cy)
            .then((foreign) => {
              if (foreign && !handedOff && useUiStore.getState().drag) {
                handedOff = true;
                cleanup();
                useUiStore.getState().setDrag(null);
                beginDragOut(ids).catch(() => undefined);
              }
            })
            .catch(() => undefined);
        }
      };

      const onUp = (ev: MouseEvent) => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        const d = useUiStore.getState().drag;
        useUiStore.getState().setDrag(null);
        if (!started || !d) return;
        const layout = useLayoutStore.getState();
        if (d.dropTarget) {
          // 落点插入位置：光标下的图标索引，否则末尾
          let index: number | undefined;
          const el = document
            .elementFromPoint(ev.clientX, ev.clientY)
            ?.closest?.("[data-icon-id]") as HTMLElement | null;
          if (el) {
            const overId = el.dataset.iconId!;
            const items = layout.fences.find((f) => f.id === d.dropTarget)!.items;
            const i = items.filter((x) => !d.ids.includes(x)).indexOf(overId);
            if (i >= 0) index = i;
          }
          layout.assignItems(d.ids, d.dropTarget, index);
          useUiStore.getState().setSelection(d.dropTarget, d.ids);
        } else {
          // 空白处松手 → 新建栅栏承接（UI 规范 3.2 方式三）
          const nid = layout.createFence(
            {
              x: ev.clientX - 40,
              y: ev.clientY - 20,
              w: DEFAULT_W,
              h: DEFAULT_H,
            },
            d.ids,
          );
          useUiStore.getState().setSelection(nid, d.ids);
          useUiStore.getState().setRenamingFence(nid);
        }
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [],
  );

  // ---------- 栅栏移动 ----------
  const onTitleMouseDown = useCallback((e: React.MouseEvent, fenceId: string) => {
    e.preventDefault();
    const layout = useLayoutStore.getState();
    const f = layout.fences.find((f) => f.id === fenceId)!;
    const r = layout.fenceRect(f);
    const offX = e.clientX - r.x;
    const offY = e.clientY - r.y;
    let started = false;
    const startX = e.clientX;
    const startY = e.clientY;

    const onMove = (ev: MouseEvent) => {
      if (
        !started &&
        Math.hypot(ev.clientX - startX, ev.clientY - startY) < DRAG_THRESHOLD
      ) {
        return;
      }
      started = true;
      useUiStore.getState().setDrag({
        ids: [],
        fromFence: fenceId,
        x: ev.clientX,
        y: ev.clientY,
        dropTarget: null,
      });
      useLayoutStore.getState().moveFence(fenceId, ev.clientX - offX, ev.clientY - offY);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      useUiStore.getState().setDrag(null);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }, []);

  // ---------- 栅栏缩放 ----------
  const onResizeMouseDown = useCallback(
    (e: React.MouseEvent, fenceId: string, dir: string) => {
      e.preventDefault();
      e.stopPropagation();
      const layout = useLayoutStore.getState();
      const f = layout.fences.find((f) => f.id === fenceId)!;
      const r0 = layout.fenceRect(f);
      const startX = e.clientX;
      const startY = e.clientY;

      const onMove = (ev: MouseEvent) => {
        const dx = ev.clientX - startX;
        const dy = ev.clientY - startY;
        let { x, y, w, h } = { ...r0 };
        if (dir.includes("e")) w = r0.w + dx;
        if (dir.includes("s")) h = r0.h + dy;
        if (dir.includes("w")) {
          w = r0.w - dx;
          x = r0.x + Math.min(dx, r0.w - MIN_W);
        }
        if (dir.includes("n")) {
          h = r0.h - dy;
          y = r0.y + Math.min(dy, r0.h - MIN_H);
        }
        useUiStore.getState().setDrag({
          ids: [],
          fromFence: fenceId,
          x: ev.clientX,
          y: ev.clientY,
          dropTarget: null,
        });
        useLayoutStore.getState().resizeFence(fenceId, { x, y, w, h });
      };
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        useUiStore.getState().setDrag(null);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [],
  );

  // ---------- 栅栏内框选 ----------
  const onBodyMouseDown = useCallback((e: React.MouseEvent, fenceId: string) => {
    if (e.button !== 0) return;
    if ((e.target as HTMLElement).closest(".icon-item")) return;
    e.preventDefault();
    useUiStore.getState().clearSelection();
    const x0 = e.clientX;
    const y0 = e.clientY;

    const onMove = (ev: MouseEvent) => {
      useUiStore.getState().setMarquee({ fenceId, x0, y0, x: ev.clientX, y: ev.clientY });
      const left = Math.min(x0, ev.clientX);
      const top = Math.min(y0, ev.clientY);
      const right = Math.max(x0, ev.clientX);
      const bottom = Math.max(y0, ev.clientY);
      const fenceEl = document.querySelector(`[data-fence-id="${fenceId}"]`);
      if (!fenceEl) return;
      const hit: string[] = [];
      fenceEl.querySelectorAll<HTMLElement>("[data-icon-id]").forEach((el) => {
        const r = el.getBoundingClientRect();
        if (r.left < right && r.right > left && r.top < bottom && r.bottom > top) {
          hit.push(el.dataset.iconId!);
        }
      });
      useUiStore.getState().setSelection(fenceId, hit);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      useUiStore.getState().setMarquee(null);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }, []);

  // ---------- 桌面空白处右键画框（Rust 钩子转发） ----------
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    onFenceCreateDrag((p) => {
      const st = useUiStore.getState();
      if (p.phase === "end") {
        st.setMarquee(null);
        const x = Math.min(p.x0, p.x);
        const y = Math.min(p.y0, p.y);
        const w = Math.abs(p.x - p.x0);
        const h = Math.abs(p.y - p.y0);
        const layout = useLayoutStore.getState();
        const nid =
          w >= 40 && h >= 40
            ? layout.createFence({ x, y, w: Math.max(w, MIN_W), h: Math.max(h, MIN_H) })
            : layout.createFence({ x, y, w: DEFAULT_W, h: DEFAULT_H });
        st.setRenamingFence(nid);
      } else {
        st.setMarquee({ fenceId: null, x0: p.x0, y0: p.y0, x: p.x, y: p.y });
      }
    }).then((fn) => (unlisten = fn));
    return () => unlisten?.();
  }, []);

  // ---------- 外部文件拖入（T3-7）：wry 原生落靶事件 ----------
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    const dpr = window.devicePixelRatio || 1;
    const fenceAt = (cx: number, cy: number): string | null => {
      const layout = useLayoutStore.getState();
      for (let i = layout.fences.length - 1; i >= 0; i--) {
        const f = layout.fences[i];
        const r = layout.fenceRect(f);
        if (cx >= r.x && cx <= r.x + r.w && cy >= r.y && cy <= r.y + r.h && !f.collapsed) {
          return f.id;
        }
      }
      return null;
    };
    getCurrentWebview()
      .onDragDropEvent((event) => {
        const st = useUiStore.getState();
        if (event.payload.type === "over") {
          const { x, y } = event.payload.position;
          st.setExtDropFence(fenceAt(x / dpr, y / dpr));
        } else if (event.payload.type === "drop") {
          const { x, y } = event.payload.position;
          const target = fenceAt(x / dpr, y / dpr);
          st.setExtDropFence(null);
          const paths = event.payload.paths;
          if (!target || !paths.length) return;
          importFiles(paths)
            .then((newIds) => {
              useLayoutStore.getState().assignItems(newIds, target);
            })
            .catch((e) => st.showToast({ msg: `导入失败: ${e}` }));
        } else {
          st.setExtDropFence(null);
        }
      })
      .then((fn) => (unlisten = fn));
    return () => unlisten?.();
  }, []);

  // ---------- 键盘 ----------
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const st = useUiStore.getState();
      if (e.key === "Escape") {
        st.setDrag(null);
        st.setMarquee(null);
        st.setMenu(null);
        st.clearSelection();
        return;
      }
      if (st.menu || (e.target instanceof HTMLElement && e.target.closest("input, textarea, button"))) return;
      const { fenceId, ids } = st.selection;
      if (!fenceId || !ids.length) return;
      if (e.key === "Delete") {
        const items = useIconStore.getState().items;
        const deletable = ids.filter((i) => items[i]?.kind !== "virtual");
        if (deletable.length) {
          deleteItems(deletable).catch((err) =>
            st.showToast({ msg: `删除失败: ${err}` }),
          );
        }
      } else if (e.key === "F2" && ids.length === 1) {
        st.setRenamingItem(ids[0]);
      } else if (e.key === "Enter" && ids.length >= 1) {
        launchItem(ids[0]).catch(() => undefined);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const onLaunch = useCallback((id: string) => {
    launchItem(id).catch((e) =>
      useUiStore.getState().showToast({ msg: `启动失败: ${e}` }),
    );
  }, []);

  // ---------- 栅栏管理菜单动作 ----------
  const menu = ui.menu;
  const menuFence = menu ? fences.find((f) => f.id === menu.fenceId) : null;
  const menuRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menu) return;
    const previous = document.activeElement;
    const node = menuRef.current;
    if (!node) return;
    const bounds = node.getBoundingClientRect();
    node.style.left = `${Math.max(4, Math.min(menu.x, window.innerWidth - bounds.width - 4))}px`;
    node.style.top = `${Math.max(4, Math.min(menu.y, window.innerHeight - bounds.height - 4))}px`;
    node.querySelector<HTMLButtonElement>("button")?.focus();
    return () => {
      const focused = document.activeElement;
      if ((focused === document.body || node.contains(focused)) && previous instanceof HTMLElement && previous.isConnected)
        previous.focus({ preventScroll: true });
    };
  }, [menu]);
  const closeMenu = () => ui.setMenu(null);
  const doDeleteFence = () => {
    if (!menuFence) return;
    const { fences: snapshot, unassignedFenceId } = useLayoutStore.getState();
    const title = menuFence.title;
    useLayoutStore.getState().deleteFence(menuFence.id);
    closeMenu();
    ui.showToast({
      msg: t("fence.deletedToast", { name: title }),
      undoLabel: t("fence.undo"),
      onUndo: () => {
        useLayoutStore.getState().restoreFences(snapshot, unassignedFenceId);
        useUiStore.getState().dismissToast();
      },
    });
  };

  // ---------- 渲染 ----------
  const marquee = ui.marquee;
  const drag = ui.drag;
  const dragGhostIds = drag?.ids.slice(0, 3) ?? [];

  return (
    <div
      style={{ position: "absolute", inset: 0 }}
      onMouseDown={() => {
        useUiStore.getState().setMenu(null);
      }}
    >
      {fences.map((f) => (
        <Fence
          key={f.id}
          fence={f}
          iconSize={iconSize}
          onIconMouseDown={onIconMouseDown}
          onLaunch={onLaunch}
          onTitleMouseDown={onTitleMouseDown}
          onResizeMouseDown={onResizeMouseDown}
          onBodyMouseDown={onBodyMouseDown}
        />
      ))}

      {marquee && (
        <div
          className="marquee"
          style={{
            left: Math.min(marquee.x0, marquee.x),
            top: Math.min(marquee.y0, marquee.y),
            width: Math.abs(marquee.x - marquee.x0),
            height: Math.abs(marquee.y - marquee.y0),
          }}
        >
          {marquee.fenceId === null && (
            <span className="size-tip">
              {Math.round(Math.abs(marquee.x - marquee.x0))} ×{" "}
              {Math.round(Math.abs(marquee.y - marquee.y0))}
            </span>
          )}
        </div>
      )}

      {drag && drag.ids.length > 0 && (
        <div className="drag-layer" style={{ left: drag.x - 24, top: drag.y - 24 }}>
          <div style={{ position: "relative" }}>
            {dragGhostIds.map((id, i) => (
              <img
                key={id}
                src={iconStore.icons[id]}
                width={48}
                height={48}
                alt=""
                style={{
                  position: i === 0 ? "relative" : "absolute",
                  left: i * 4,
                  top: i * 4,
                  zIndex: -i,
                }}
              />
            ))}
            {drag.ids.length > 1 && (
              <span className="count-badge">{drag.ids.length}</span>
            )}
          </div>
        </div>
      )}

      {menu && menuFence && (
        <div
          ref={menuRef}
          className="ctx-menu"
          role="menu" aria-label={menuFence.title}
          style={{ left: menu.x, top: menu.y }}
          onMouseDown={(e) => e.stopPropagation()}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); closeMenu(); return; }
            if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
            e.preventDefault();
            const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button"));
            const index = items.indexOf(document.activeElement as HTMLButtonElement);
            const next = e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : (index + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
            items[next]?.focus();
          }}
        >
          <button type="button" role="menuitem"
            className="item"
            onClick={() => {
              ui.setRenamingFence(menuFence.id);
              closeMenu();
            }}
          >
            {t("fence.rename")}
          </button>
          <button type="button" role="menuitem"
            className="item"
            onClick={() => {
              useLayoutStore.getState().toggleCollapse(menuFence.id);
              closeMenu();
            }}
          >
            {menuFence.collapsed ? t("fence.expand") : t("fence.collapse")}
          </button>
          <div className="sep" role="separator" />
          <button type="button" role="menuitemradio" aria-checked={menuFence.viewMode === "icons" || !menuFence.viewMode} className={"item" + (menuFence.viewMode === "icons" || !menuFence.viewMode ? " is-current" : "")} onClick={() => {
            useLayoutStore.getState().setViewMode(menuFence.id, "icons"); closeMenu();
          }}>{t("fence.icons")}</button>
          <button type="button" role="menuitemradio" aria-checked={menuFence.viewMode === "details" || menuFence.viewMode === "tiles"} className={"item" + (menuFence.viewMode === "details" || menuFence.viewMode === "tiles" ? " is-current" : "")} onClick={() => {
            useLayoutStore.getState().setViewMode(menuFence.id, "details"); closeMenu();
          }}>{t("fence.details")}</button>
          <button type="button" role="menuitem"
            className="item"
            onClick={() => {
              const nid = useLayoutStore.getState().createFence({
                x: menu.x + 20,
                y: menu.y + 20,
                w: DEFAULT_W,
                h: DEFAULT_H,
              });
              useUiStore.getState().setRenamingFence(nid);
              closeMenu();
            }}
          >
            {t("fence.createHere")}
          </button>
          <div className="sep" role="separator" />
          <button type="button" role="menuitem" className="item is-danger" onClick={doDeleteFence}>
            {t("fence.delete")}
          </button>
        </div>
      )}

      {ui.toast && (
        <div className="toast" role="status" aria-live="polite">
          <span>{ui.toast.msg}</span>
          {ui.toast.onUndo && (
            <button onClick={ui.toast.onUndo}>{ui.toast.undoLabel}</button>
          )}
        </div>
      )}
    </div>
  );
}

export { TITLEBAR_H };
