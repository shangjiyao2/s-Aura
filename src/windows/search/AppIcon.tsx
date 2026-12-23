import { useEffect, useRef, useState } from "react";
import { getLauncherIcon, getSearchFileIcon } from "@/ipc";

const CACHE_LIMIT = 128;
const CONCURRENCY = 3;
const cache = new Map<string, string>();
const pending = new Map<string, Promise<string>>();
const failed = new Set<string>();
const queue: (() => Promise<void>)[] = [];
let running = 0;

function pump() {
  while (running < CONCURRENCY && queue.length) {
    const job = queue.shift()!;
    running += 1;
    void job().finally(() => { running -= 1; pump(); });
  }
}

type IconKind = "app" | "file" | "folder";
const iconKey = (id: string, kind: IconKind) => kind + ":" + id;

function requestIcon(id: string, kind: IconKind): Promise<string> {
  const key = iconKey(id, kind);
  const hit = cache.get(key);
  if (hit) {
    cache.delete(key);
    cache.set(key, hit);
    return Promise.resolve(hit);
  }
  if (failed.has(key)) return Promise.reject(new Error("icon unavailable"));
  const existing = pending.get(key);
  if (existing) return existing;
  const result = new Promise<string>((resolve, reject) => {
    queue.push(async () => {
      try {
        const icon = await (kind === "app" ? getLauncherIcon(id, 64) : getSearchFileIcon(id, 32));
        cache.set(key, icon);
        if (cache.size > CACHE_LIMIT) cache.delete(cache.keys().next().value!);
        resolve(icon);
      } catch (error) {
        failed.add(key);
        if (failed.size > CACHE_LIMIT) failed.delete(failed.values().next().value!);
        reject(error);
      } finally {
        pending.delete(key);
      }
    });
  });
  pending.set(key, result);
  pump();
  return result;
}

export function clearLauncherIconFailures() { failed.clear(); }

/** 只在进入可视区时获取图标；搜索服务的并发与前端缓存均有明确上限。 */
export function AppIcon({ id, kind = "app" }: { id: string; kind?: IconKind }) {
  const key = iconKey(id, kind);
  const element = useRef<HTMLSpanElement>(null);
  const [src, setSrc] = useState(() => cache.get(key));
  useEffect(() => {
    let disposed = false;
    const fetch = () => {
      void requestIcon(id, kind).then((icon) => { if (!disposed) setSrc(icon); }).catch(() => {});
    };
    if (cache.has(key)) { setSrc(cache.get(key)); return; }
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        observer.disconnect();
        fetch();
      }
    }, { rootMargin: "100px" });
    if (element.current) observer.observe(element.current);
    return () => { disposed = true; observer.disconnect(); };
  }, [id, key, kind]);
  return <span className="app-icon" ref={element} aria-hidden="true">
    {src ? <img src={src} alt="" draggable={false} /> :
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5">
        {kind === "folder" ? <path d="M3 7a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" /> : kind === "file" ? <><path d="M6 3h8l4 4v14H6V3Z" /><path d="M14 3v5h4M9 12h6M9 16h6" /></> : <>
          <rect x="3.5" y="3.5" width="7" height="7" rx="2" />
          <rect x="13.5" y="3.5" width="7" height="7" rx="2" />
          <rect x="3.5" y="13.5" width="7" height="7" rx="2" />
          <rect x="13.5" y="13.5" width="7" height="7" rx="2" />
        </>}
      </svg>}
  </span>;
}
