import { useCallback, useEffect, useRef, useState } from "react";
import { getEverythingStatus, searchEverything } from "@/ipc";
import type { EverythingStatus, FileSearchPage, FileSearchRequest, SearchScope } from "@/ipc/types";
import { acceptsFileResponse, fileRequestKey } from "./fileModel";

let nextRequestId = 0;
const unavailable: EverythingStatus = { available: false, version: null, error: null };

export function useEverythingStatus(desktopHost: boolean) {
  const [status, setStatus] = useState<EverythingStatus>(unavailable);
  const [checking, setChecking] = useState(desktopHost);
  const [epoch, setEpoch] = useState(0);
  const generation = useRef(0);
  const mounted = useRef(true);
  const retry = useCallback(async () => {
    if (!desktopHost) return;
    const current = ++generation.current;
    setChecking(true);
    try {
      const next = await getEverythingStatus();
      if (mounted.current && generation.current === current) { setStatus(next); setEpoch((value) => value + 1); }
    } catch (error) {
      if (mounted.current && generation.current === current) setStatus({ ...unavailable, error: String(error) });
    } finally {
      if (mounted.current && generation.current === current) setChecking(false);
    }
  }, [desktopHost]);
  useEffect(() => {
    mounted.current = true;
    void retry();
    return () => { mounted.current = false; generation.current += 1; };
  }, [retry]);
  return { status, checking, epoch, retry };
}

interface QueryState { key: string; page: FileSearchPage | null; loading: boolean; error: string | null }

/** 每个分类独立查询和更新，不让慢文件查询阻塞应用或另一个分类。 */
export function useFileSearch({ query, category, enabled, limit, sort, available, epoch, scope="all" }: {
  query: string; category: "file" | "folder"; enabled: boolean; limit: number;
  sort: FileSearchRequest["sort"]; available: boolean; epoch: number;
  scope?: SearchScope;
}) {
  const [offset, setOffset] = useState(0);
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<QueryState>({ key: "", page: null, loading: false, error: null });
  const generation = useRef(0);
  const text = query.trim();
  useEffect(() => { setOffset(0); }, [text, category, enabled, limit, sort, scope]);
  const key = fileRequestKey({ query: text, category, offset, limit, sort, scope });
  useEffect(() => {
    const current = ++generation.current;
    if (!enabled || !available || !text) { setState({ key, page: null, loading: false, error: null }); return; }
    setState({ key, page: null, loading: true, error: null });
    const timer = window.setTimeout(() => {
      const requestId = ++nextRequestId;
      void searchEverything({ query: text, category, offset, limit, sort, requestId, scope }).then((page) => {
        if (!acceptsFileResponse(requestId, page.requestId, current, generation.current)) return;
        setState({ key, page, loading: false, error: null });
      }).catch((error) => {
        if (generation.current === current) setState({ key, page: null, loading: false, error: String(error) });
      });
    }, 150);
    return () => { window.clearTimeout(timer); generation.current += 1; };
  }, [text, category, enabled, limit, sort, available, offset, key, epoch, attempt, scope]);
  const valid = enabled && available && text.length > 0 && state.key === key;
  return {
    page: valid ? state.page : null,
    loading: enabled && available && text.length > 0 && (!valid || state.loading),
    error: valid ? state.error : null,
    offset,
    previous: () => setOffset((value) => Math.max(0, value - limit)),
    next: () => setOffset((value) => value + limit),
    retry: () => setAttempt((value) => value + 1),
  };
}

export type FileSearchState = ReturnType<typeof useFileSearch>;
