import React, { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { showContextMenu } from "@/ipc";
import { useIconStore } from "@/stores/iconStore";
import { useLayoutStore } from "@/stores/layoutStore";
import { useUiStore } from "@/stores/uiStore";
import { formatFileSize, formatModified } from "../search/fileModel";
import { detailColumns } from "./presentation";

interface Props {
  id: string;
  fenceId: string;
  iconSize: number;
  onIconMouseDown: (e: React.MouseEvent, fenceId: string, id: string) => void;
  onLaunch: (id: string) => void;
  details?: boolean;
  fenceWidth?: number;
  tabIndex?: number;
}

/** 单个图标（UI 规范 4.2）：悬停/选中/重命名/飞入状态；右键走系统原生菜单。 */
export function IconItem({ id, fenceId, iconSize, onIconMouseDown, onLaunch, details = false, fenceWidth = 0, tabIndex = -1 }: Props) {
  const { t, i18n } = useTranslation();
  const item = useIconStore((s) => s.items[id]);
  const icon = useIconStore((s) => s.icons[id]);
  const fresh = useIconStore((s) => s.freshIds.has(id));
  const fetchIcon = useIconStore((s) => s.fetchIcon);
  const selected = useUiStore(
    (s) => s.selection.fenceId === fenceId && s.selection.ids.includes(id),
  );
  const renaming = useUiStore((s) => s.renamingItem === id);
  const setRenamingItem = useUiStore((s) => s.setRenamingItem);
  const setSelection = useUiStore((s) => s.setSelection);
  const selection = useUiStore((s) => s.selection);
  const renameItem = useLayoutStore((s) => s.renameItem);
  const showToast = useUiStore((s) => s.showToast);
  const inputRef = useRef<HTMLInputElement>(null);
  const renameSubmitted = useRef(false);
  const [draft, setDraft] = useState("");
  const element = useRef<HTMLDivElement>(null);
  const pointerFocus = useRef(false);

  useEffect(() => {
    let disposed = false;
    let visible = false;
    let retryTimer: number | undefined;
    let retries = 0;
    const load = () => {
      if (disposed || !visible) return;
      void fetchIcon(id, iconSize).catch(() => {
        if (!disposed && visible && retries++ < 2) retryTimer = window.setTimeout(load, 1400);
      });
    };
    const observer = new IntersectionObserver((entries) => {
      visible = entries.some((entry) => entry.isIntersecting);
      if (visible) load();
    }, { rootMargin: "80px" });
    if (element.current) observer.observe(element.current);
    return () => { disposed = true; observer.disconnect(); window.clearTimeout(retryTimer); };
  }, [id, iconSize, item?.version, fetchIcon]);

  useEffect(() => {
    if (renaming && item) {
      renameSubmitted.current = false;
      setDraft(item.displayName);
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [renaming, item]);

  if (!item) return null;
  const columns = detailColumns(fenceWidth);
  const fileType = item.kind === "folder" ? t("categories.folders") : item.ext.toUpperCase() || "—";
  const modified = details ? formatModified(item.modified == null ? null : item.modified * 1000, i18n.language.startsWith("en")) : "";

  const commitRename = () => {
    if (renameSubmitted.current) return;
    renameSubmitted.current = true;
    setRenamingItem(null);
    const name = draft.trim();
    if (!name || name === item.displayName || item.kind === "virtual") return;
    // 显示名未含扩展名时补回原扩展名（隐藏扩展名场景）
    const needExt =
      item.ext &&
      item.kind !== "folder" &&
      !item.displayName.toLowerCase().endsWith(`.${item.ext}`);
    const fileName = needExt ? `${name}.${item.ext}` : name;
    renameItem(id, fileName).catch((e) => {
      showToast({ msg: t("fence.renameFailed", { error: String(e) }) });
    });
  };

  const onContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    let ids = selection.fenceId === fenceId ? selection.ids : [];
    if (!ids.includes(id)) {
      ids = [id];
      setSelection(fenceId, ids);
    }
    showContextMenu(ids, e.clientX, e.clientY).catch(() => undefined);
  };

  return (
    <div
      ref={element}
      role="option"
      aria-selected={selected}
      aria-label={item.displayName}
      tabIndex={tabIndex}
      className={`icon-item${details ? " is-details" : ""}${selected ? " selected" : ""}${fresh ? " fly-in" : ""}`}
      data-icon-id={id}
      title={item.displayName + (details ? "\n" + [fileType, formatFileSize(item.size ?? null), modified].join(" · ") : "")}
      onMouseDown={(e) => {
        pointerFocus.current = true; element.current?.focus({ preventScroll: true }); pointerFocus.current = false;
        onIconMouseDown(e, fenceId, id);
      }}
      onFocus={() => { if (!pointerFocus.current && !selected) setSelection(fenceId, [id]); }}
      onKeyDown={(e) => {
        if ((e.target as HTMLElement).tagName === "INPUT") return;
        if (e.key === "Enter") { e.preventDefault(); e.stopPropagation(); onLaunch(id); return; }
        if (e.key === " ") { e.preventDefault(); e.stopPropagation(); setSelection(fenceId, [id]); return; }
        if (!e.key.startsWith("Arrow")) return;
        const siblings = Array.from(element.current?.parentElement?.querySelectorAll<HTMLElement>("[data-icon-id]") ?? []);
        const at = siblings.indexOf(element.current!);
        const columns = details ? 1 : Math.max(1, Math.floor((element.current?.parentElement?.clientWidth ?? 1) / (iconSize + 30)));
        const delta = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : e.key === "ArrowUp" ? -columns : columns;
        e.preventDefault(); e.stopPropagation();
        siblings[Math.max(0, Math.min(siblings.length - 1, at + delta))]?.focus();
      }}
      onDoubleClick={() => onLaunch(id)}
      onContextMenu={onContextMenu}
    >
      <span className="item-icon-slot">{icon ? (
        <img src={icon} draggable={false} alt="" />
      ) : (
        <div className="icon-placeholder" aria-hidden="true">{item.kind === "folder" ? "▰" : item.kind === "lnk" ? "↗" : "▤"}</div>
      )}</span>
      {renaming ? (
        <input
          ref={inputRef}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={commitRename}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") commitRename();
            if (e.key === "Escape") setRenamingItem(null);
          }}
          onMouseDown={(e) => e.stopPropagation()}
        />
      ) : (
        <span className="item-copy">
          <span className="label">{item.displayName}</span>
          {details && <span className="item-metadata">
            {columns.type ? item.path : fileType}
          </span>}
        </span>
      )}
      {details && !renaming && <>
        {columns.date && <span className="item-column item-date">{modified}</span>}
        {columns.type && <span className="item-column item-type">{fileType}</span>}
        {columns.size && <span className="item-column item-size">{item.kind === "folder" ? "—" : formatFileSize(item.size ?? null)}</span>}
      </>}
    </div>
  );
}
