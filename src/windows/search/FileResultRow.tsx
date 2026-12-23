import type { SearchFileItem } from "@/ipc/types";
import { AppIcon } from "./AppIcon";
import { formatFileSize, formatModified } from "./fileModel";

export function FileResultRow({ item, selected, busy, english, onSelect, onOpen, onReveal, onCopy, onMenu }: {
  item: SearchFileItem; selected: boolean; busy: boolean; english: boolean;
  onSelect: () => void; onOpen: () => void; onReveal: () => void; onCopy: () => void;
  onMenu: (x: number, y: number) => void;
}) {
  const copy = english ? "Copy path" : "复制路径";
  const reveal = english ? "Show in folder" : "打开所在位置";
  return <article className={"file-result-row kind-" + item.kind + (selected ? " is-selected" : "")}
    onContextMenu={(event) => { event.preventDefault(); onMenu(event.clientX, event.clientY); }}>
    <button className="file-row-main" data-result-id={"file:" + item.id} title={item.path} aria-pressed={selected} disabled={busy}
      onFocus={onSelect} onClick={onSelect} onDoubleClick={onOpen}>
      <AppIcon id={item.id} kind={item.kind} />
      <span className="file-row-copy"><span className="file-row-title"><span className="file-row-name">{item.name}</span>
        {item.kind === "file" && item.extension && <span className="file-row-type" title={item.extension}>{item.extension.toUpperCase()}</span>}
      </span><span className="file-row-path">{item.parentPath}</span></span>
    </button>
    <div className="file-row-meta" title={item.kind === "folder" ? formatModified(item.modified, english) : formatFileSize(item.size) + " · " + formatModified(item.modified, english)}>
      {item.kind === "file" && <span className="file-row-size">{formatFileSize(item.size)}</span>}
      <span className="file-row-modified">{formatModified(item.modified, english)}</span>
    </div>
    <div className="file-row-actions">
      <button className="icon-button" title={copy} aria-label={copy + " · " + item.name} disabled={busy} onClick={onCopy}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><rect x="8" y="8" width="11" height="12" rx="2" /><path d="M15 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3" /></svg>
      </button>
      <button className="icon-button" title={reveal} aria-label={reveal + " · " + item.name} disabled={busy} onClick={onReveal}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M10 5H4a2 2 0 0 0-2 2v11a2 2 0 0 0 2 2h15a2 2 0 0 0 2-2v-6M14 3h7v7M21 3l-9 9" /></svg>
      </button>
    </div>
  </article>;
}
