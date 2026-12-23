import { useEffect, useRef, useState } from "react";
import { Button, Select, Switch } from "antd";
import { getLauncherSnapshot, onLauncherAppsChanged, pickLauncherApp, refreshLauncherApps } from "@/ipc";
import type { LauncherSnapshot } from "@/ipc/types";
import { setGestureAutoExecute, setGestureBinding, type GestureSnapshot } from "@/ipc/gestures";

export function GestureBindings({ snapshot, blocked, desktopHost, english, run }: {
  snapshot: GestureSnapshot | null; blocked: boolean; desktopHost: boolean; english: boolean;
  run: (action: () => Promise<GestureSnapshot | void>) => Promise<void>;
}) {
  const [catalog, setCatalog] = useState<LauncherSnapshot | null>(null);
  const [catalogError, setCatalogError] = useState<string | null>(null);
  const [catalogBusy, setCatalogBusy] = useState(false);
  const [character, setCharacter] = useState("C");
  const [appId, setAppId] = useState<string | undefined>();
  const revision = useRef(0);
  const lifetime = useRef(0);
  const bindingId = snapshot?.bindings[character]?.appId;
  useEffect(() => { setAppId(bindingId); }, [character, bindingId]);
  useEffect(() => {
    let alive = true; let unlisten: (() => void) | undefined;
    ++lifetime.current;
    if (!desktopHost) return () => { alive = false; ++lifetime.current; };
    void (async () => {
      try {
        const stop = await onLauncherAppsChanged(next => { if (alive) { ++revision.current; setCatalog(next); } });
        if (!alive) { stop(); return; } unlisten = stop;
        const before = revision.current;
        const next = await getLauncherSnapshot();
        if (alive && before === revision.current) setCatalog(next);
        if (alive && !next.ready && !next.refreshing) await refreshLauncherApps();
      } catch (error) { if (alive) setCatalogError(String(error)); }
    })();
    return () => { alive = false; ++lifetime.current; unlisten?.(); };
  }, [desktopHost]);
  const apps = catalog?.apps.filter(app => !app.hidden) ?? [];
  const chosen = apps.some(app => app.id === appId);
  const sourceLabels: Record<string,string> = english ? {custom:"Added manually",startMenu:"Start menu",desktop:"Desktop",windows:"Windows apps"} : {custom:"手动添加",startMenu:"开始菜单",desktop:"桌面",windows:"Windows 应用"};
  const options = apps.map(app => ({ value: app.id, label: app.name + " · " + (sourceLabels[app.source] ?? app.source) }));
  if (appId && !chosen) options.push({ value: appId, label: (snapshot?.bindings[character]?.appName ?? appId) + (english ? " · unavailable" : " · 不可用") });
  const refresh = async (pick: boolean) => {
    if (catalogBusy || blocked) return;
    setCatalogBusy(true); setCatalogError(null);
    const generation = lifetime.current, before = revision.current;
    try { const next = await (pick ? pickLauncherApp() : refreshLauncherApps()); if (generation === lifetime.current && before === revision.current) setCatalog(next); }
    catch (error) { if (generation === lifetime.current) setCatalogError(String(error)); }
    finally { if (generation === lifetime.current) setCatalogBusy(false); }
  };
  const disabled = blocked || catalogBusy || !!snapshot?.capturing;
  const action = snapshot?.lastExecution;
  const actionText = !action ? "" : action.status === "pending" ? (english ? "Opening or switching…" : "正在启动或切换…")
    : action.status === "launched" ? (english ? "Launch request accepted" : "已提交应用启动")
    : action.status === "switched" ? (english ? "Switched to existing window" : "已切换到已有窗口")
    : action.status === "failed" ? action.error
    : action.status === "unbound" ? (english ? "No app bound; no action" : "此字符未绑定应用，未执行")
    : (english ? "Recognition uncertain; no action" : "识别不确定，未执行");
  return <section className="settings-card gesture-bindings" aria-labelledby="gesture-bindings-title">
    <h2 className="card-heading" id="gesture-bindings-title">{english ? "App bindings" : "应用绑定与自动执行"}</h2>
    <div className="card-body">
      <div className="setting-row"><div className="setting-copy">
        <span className="setting-label">{english ? "Automatically launch or switch" : "识别后自动启动 / 切换"}</span>
        <span className="setting-hint">{english ? "Reliable, bound characters switch to an existing visible window or launch the app. Turn this off while calibrating." : "可靠识别且已绑定时，优先切到已有可见窗口；没有窗口时启动。录制校准时请关闭此开关。"}</span>
      </div><div className="setting-control"><Switch aria-label={english ? "Automatically launch or switch" : "识别后自动启动 / 切换"} checked={snapshot?.autoExecute ?? false} disabled={disabled}
        onChange={enabled => void run(() => setGestureAutoExecute(enabled))} /></div></div>
      <form className="gesture-binding-form" onSubmit={event => { event.preventDefault(); if (appId && chosen && !disabled) void run(() => setGestureBinding(character, appId)); }}>
        <label htmlFor="gesture-binding-character">{english ? "Character" : "字符"}<Select id="gesture-binding-character" aria-label={english ? "Bound character" : "绑定字符"} value={character} disabled={disabled}
          options={[..."ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"].map(value => ({value,label:value}))} onChange={setCharacter} /></label>
        <label className="gesture-binding-app" htmlFor="gesture-binding-app">{english ? "App" : "应用"}<Select id="gesture-binding-app" aria-label={english ? "Bound app" : "绑定应用"} value={appId} showSearch disabled={disabled} options={options}
          placeholder={english ? "Choose an app" : "选择应用"} optionFilterProp="label" onChange={setAppId} /></label>
        <Button htmlType="submit" type="primary" disabled={disabled || !chosen || appId === bindingId}>{english ? "Save binding" : "保存绑定"}</Button>
      </form>
      <div className="card-actions"><Button disabled={disabled} onClick={() => void refresh(false)}>{english ? "Refresh apps" : "刷新应用"}</Button><Button disabled={disabled} onClick={() => void refresh(true)}>{english ? "Add EXE / shortcut" : "添加 EXE / 快捷方式"}</Button></div>
      {(catalogError || catalog?.error) && <p className="gesture-error" role="alert">{catalogError || catalog?.error}</p>}
      {catalog?.refreshing && <p className="card-description" role="status">{english ? "Refreshing app catalog…" : "正在刷新应用目录…"}</p>}
      <ul className="gesture-binding-list">{Object.entries(snapshot?.bindings ?? {}).sort(([a],[b]) => a.localeCompare(b)).map(([label,binding]) =>
        <li key={label}><strong>{label}</strong><span>{binding.appName}{!apps.some(app => app.id === binding.appId) && (english ? " · unavailable" : " · 不可用")}</span>
          <Button size="small" disabled={disabled} onClick={() => void run(() => setGestureBinding(label,null))}>{english ? "Unbind" : "解除绑定"}</Button></li>
      )}</ul>
      {!Object.keys(snapshot?.bindings ?? {}).length && <p className="card-description">{english ? "Bind a character to an app first." : "先为字母或数字绑定一个应用。"}</p>}
      {action && <div className={"gesture-action-result " + action.status} role="status"><strong>{action.label}{action.appName ? " → " + action.appName : ""}</strong><span>{actionText}</span></div>}
    </div>
  </section>;
}
