import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { FenceConfig } from "@/ipc/types";
import { TITLEBAR_H, useLayoutStore } from "@/stores/layoutStore";
import { useUiStore } from "@/stores/uiStore";
import { IconItem } from "./IconItem";
import { usesNarrowActions } from "./presentation";

interface Props {
  fence: FenceConfig;
  iconSize: number;
  onIconMouseDown: (e: React.MouseEvent, fenceId: string, id: string) => void;
  onLaunch: (id: string) => void;
  onTitleMouseDown: (e: React.MouseEvent, fenceId: string) => void;
  onResizeMouseDown: (e: React.MouseEvent, fenceId: string, dir: string) => void;
  onBodyMouseDown: (e: React.MouseEvent, fenceId: string) => void;
}

const DIRS = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

/** 单个栅栏（UI 规范 4.1）：常驻标题栏、折叠/悬停预览、8 向缩放。 */
export function Fence({
  fence,
  iconSize,
  onIconMouseDown,
  onLaunch,
  onTitleMouseDown,
  onResizeMouseDown,
  onBodyMouseDown,
}: Props) {
  const { t } = useTranslation();
  const fenceRect = useLayoutStore((s) => s.fenceRect);
  const toggleCollapse = useLayoutStore((s) => s.toggleCollapse);
  const renameFence = useLayoutStore((s) => s.renameFence);
  const drag = useUiStore((s) => s.drag);
  const extDropFence = useUiStore((s) => s.extDropFence);
  const renaming = useUiStore((s) => s.renamingFence === fence.id);
  const setRenamingFence = useUiStore((s) => s.setRenamingFence);
  const setMenu = useUiStore((s) => s.setMenu);
  const menu = useUiStore((s) => s.menu);
  const setViewMode = useLayoutStore((s) => s.setViewMode);
  const selection = useUiStore((state) => state.selection);
  const selectedIds = selection.fenceId === fence.id ? selection.ids : [];

  const [draft, setDraft] = useState(fence.title);
  const [previewOpen, setPreviewOpen] = useState(false);
  const hoverTimer = useRef<number>();
  const inputRef = useRef<HTMLInputElement>(null);

  const r = fenceRect(fence);
  const details = fence.viewMode === "details" || fence.viewMode === "tiles";
  const narrow = usesNarrowActions(r.w);
  const isDropTarget =
    (drag?.dropTarget === fence.id && drag.ids.length > 0) ||
    extDropFence === fence.id;
  const isMovingSelf = drag !== null && drag.ids.length === 0 && drag.fromFence === fence.id;

  useEffect(() => {
    if (renaming) {
      setDraft(fence.title);
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [renaming, fence.title]);

  const commitRename = () => {
    setRenamingFence(null);
    const name = draft.trim();
    if (name && name !== fence.title) renameFence(fence.id, name);
  };

  const onTitleContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    setMenu({ fenceId: fence.id, x: e.clientX, y: e.clientY });
  };

  const onTitleEnter = () => {
    if (!fence.collapsed) return;
    hoverTimer.current = window.setTimeout(() => setPreviewOpen(true), 400);
  };
  const onTitleLeave = () => {
    window.clearTimeout(hoverTimer.current);
  };
  useEffect(() => () => window.clearTimeout(hoverTimer.current), []);

  const grid = (
    <>
      {fence.items.map((id) => (
        <IconItem
          key={id}
          id={id}
          fenceId={fence.id}
          iconSize={details ? 24 : iconSize}
          details={details}
          fenceWidth={r.w}
          tabIndex={id === (selectedIds[0] ?? fence.items[0]) ? 0 : -1}
          onIconMouseDown={onIconMouseDown}
          onLaunch={onLaunch}
        />
      ))}
    </>
  );

  return (
    <div
      className={`fence${narrow ? " narrow" : ""}${details ? " details-view" : ""}${fence.collapsed ? " collapsed" : ""}${isDropTarget ? " drop-target" : ""}${isMovingSelf ? " dragging" : ""}`}
      data-fence-id={fence.id}
      style={{ left: r.x, top: r.y, width: r.w, height: r.h, "--title-actions": narrow ? "22px" : "66px" } as React.CSSProperties}
      onMouseLeave={() => setPreviewOpen(false)}
    >
      <div
        className="fence-titlebar"
        onMouseDown={(e) => {
          if (e.button === 0 && !renaming) onTitleMouseDown(e, fence.id);
        }}
        onDoubleClick={() => {
          setPreviewOpen(false);
          toggleCollapse(fence.id);
        }}
        onContextMenu={onTitleContextMenu}
        onMouseEnter={onTitleEnter}
        onMouseLeave={onTitleLeave}
      >
        <svg className="fence-title-icon" viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden="true">
          <rect x="3" y="3" width="14" height="14" rx="3" /><path d="M3 8h14" />
        </svg>
        {renaming ? (
          <input
            ref={inputRef}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={commitRename}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter") commitRename();
              if (e.key === "Escape") setRenamingFence(null);
            }}
            onMouseDown={(e) => e.stopPropagation()}
          />
        ) : (
          <span className="title" title={fence.title}>{fence.title}</span>
        )}
        <div className="fence-title-actions" onMouseDown={(event) => event.stopPropagation()} onDoubleClick={(event) => event.stopPropagation()}>
        {!narrow && <button type="button" className="view-btn"
          aria-label={details ? t("fence.icons") : t("fence.details")}
          title={details ? t("fence.icons") : t("fence.details")}
          onClick={() => setViewMode(fence.id, details ? "icons" : "details")}>
          {details ? "▦" : "☷"}
        </button>}
        {!narrow && <button
          type="button"
          className="collapse-btn"
          aria-label={fence.collapsed ? t("fence.expand") : t("fence.collapse")}
          aria-expanded={!fence.collapsed}
          title={fence.collapsed ? t("fence.expand") : t("fence.collapse")}
          onMouseDown={(e) => e.stopPropagation()}
          onClick={() => {
            setPreviewOpen(false);
            toggleCollapse(fence.id);
          }}
        >
          {fence.collapsed ? "▾" : "▴"}
        </button>}
        <button type="button" className="more-btn" aria-label={t("fence.more")} title={t("fence.more")}
          aria-haspopup="menu" aria-expanded={menu?.fenceId === fence.id}
          onClick={(event) => {
            event.stopPropagation();
            const rect = event.currentTarget.getBoundingClientRect();
            setMenu({ fenceId: fence.id, x: rect.right - 140, y: rect.bottom });
          }}>⋯</button>
        </div>
      </div>

      {!fence.collapsed && (
        <div
          className="fence-body"
          role="listbox"
          aria-label={fence.title}
          aria-multiselectable="true"
          onMouseDown={(e) => onBodyMouseDown(e, fence.id)}
          onContextMenu={(e) => {
            // 背景（非图标）右键 → 栅栏管理菜单
            if ((e.target as HTMLElement).closest(".icon-item")) return;
            e.preventDefault();
            setMenu({ fenceId: fence.id, x: e.clientX, y: e.clientY });
          }}
        >
          {grid}
        </div>
      )}

      {fence.collapsed && previewOpen && (
        <div className="fence-preview" role="listbox" aria-label={fence.title} aria-multiselectable="true" onMouseDown={(e) => onBodyMouseDown(e, fence.id)}>
          {grid}
        </div>
      )}

      {!fence.collapsed &&
        DIRS.map((d) => (
          <div
            key={d}
            className={`resize-handle ${d}`}
            onMouseDown={(e) => {
              if (e.button === 0) onResizeMouseDown(e, fence.id, d);
            }}
          />
        ))}
    </div>
  );
}

export { TITLEBAR_H };
