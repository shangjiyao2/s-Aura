import { useEffect, useRef, useState } from "react";
import { Button, Input, Switch } from "antd";
import {
  cancelGestureCapture, configureGestures, getGestureSettings, onGestureStateChanged, saveGestureTemplate,
  type GesturePoint, type GestureSnapshot,
} from "@/ipc/gestures";
import { ShortcutInput } from "./ShortcutInput";
import { GestureBindings } from "./GestureBindings";
import "./gestureSettings.css";

const zh = {
  shortcutSection: "全局手势快捷键", enable: "开启轨迹采集",
  enableHint: "独立于桌面整理和搜索功能。开启后，按住快捷键即可在普通桌面应用中绘制。",
  shortcut: "手势快捷键", saveShortcut: "保存快捷键", invalidShortcut: "请使用包含 Ctrl 或 Alt 的有效组合键。",
  shortcutHint: "可手动输入或点击录入。快捷键冲突时保留原设置。",
  disabled: "轨迹采集已关闭", ready: "快捷键已启用，按住即可绘制", unavailable: "快捷键尚未启用",
  capturing: "正在采集轨迹，松开任意快捷键按键结束", complete: "轨迹已完成，可以命名保存",
  instructionHold: "按住", instructionDraw: "并移动鼠标画出单笔字母或数字，无需按鼠标键。",
  instructionRelease: "松开组合中的任意按键结束；按 Esc 取消本次采集。",
  instructionSave: "松键后回到此页查看识别结果；可以修改字符名称并保存个人写法。",
  captureSection: "本次轨迹", emptyCapture: "还没有轨迹。开启采集后，按住快捷键开始绘制。",
  activeCapture: "正在屏幕上绘制轨迹…", preview: "本次鼠标轨迹预览",
  points: "个采样点", seconds: "秒", label: "手势名称", labelHint: "一个字母或数字，例如 C、2",
  invalidLabel: "请输入一个 A–Z 字母或 0–9 数字。", saveTemplate: "保存手势", cancel: "取消采集",
  replacementHint: "每个字母或数字保留一个手势；保存同名手势会替换之前的录制。",
  saved: "本次轨迹已保存。再次绘制可录制新的示例。", templates: "已录制手势",
  emptyTemplates: "尚未保存手势。保存后会保留轨迹和名称，重启后仍可查看。",
  firstVersion: "内置 A–Z、0–9 单笔手势识别；绑定应用并开启自动执行后，松键即可启动或切换。",
  recognized: "识别结果", ambiguous: "字符相近，暂不判定", unmatched: "未识别，请按标准写法重画或录制校准",
  candidates: "相似候选", scoreHint: "相似度是轨迹匹配分数，不代表识别正确率。",
  builtin: "标准写法", custom: "个人写法", standards: "查看 36 个字符的标准写法",
  standardHint: "点击字符查看轨迹。起点是空心圆，终点是实心圆；部分字母需沿已有线段回描，一次按住完成。数字 0 窄于字母 O；大写 I 带上下横线，数字 1 带起笔斜线。",
  loading: "正在读取手势设置…", retry: "重试", browser: "请在 s-Aura 桌面程序中使用全局采集。",
};
const en: typeof zh = {
  shortcutSection: "Global gesture shortcut", enable: "Enable trajectory capture",
  enableHint: "Independent of desktop organization and search. Hold the shortcut to draw over ordinary desktop apps.",
  shortcut: "Gesture shortcut", saveShortcut: "Save shortcut", invalidShortcut: "Use a valid shortcut containing Ctrl or Alt.",
  shortcutHint: "Type a shortcut or click Record. Conflicts keep your previous setting.",
  disabled: "Trajectory capture is off", ready: "Shortcut enabled. Hold it to draw.", unavailable: "Shortcut is not enabled yet",
  capturing: "Capturing. Release any shortcut key to finish.", complete: "Trajectory ready to name and save",
  instructionHold: "Hold", instructionDraw: "and move the mouse to draw a single-stroke letter or digit. No mouse button is needed.",
  instructionRelease: "Release any shortcut key to finish; press Esc to cancel this capture.",
  instructionSave: "Return here to see the recognized character. Edit its name and save to calibrate your writing.",
  captureSection: "Current trajectory", emptyCapture: "No trajectory yet. Enable capture, then hold the shortcut to draw.",
  activeCapture: "Drawing the trajectory on screen…", preview: "Current mouse trajectory preview",
  points: "sample points", seconds: "s", label: "Gesture name", labelHint: "One letter or digit, e.g. C or 2",
  invalidLabel: "Enter one letter A–Z or digit 0–9.", saveTemplate: "Save gesture", cancel: "Cancel capture",
  replacementHint: "Each letter or digit keeps one gesture. Saving the same name replaces its previous recording.",
  saved: "This trajectory was saved. Draw again to record another example.", templates: "Recorded gestures",
  emptyTemplates: "No saved gestures yet. Saved trajectories and names remain available after restart.",
  firstVersion: "Built-in A–Z and 0–9 single-stroke recognition. Bind apps and enable automatic execution to launch or switch on release.",
  recognized: "Recognized character", ambiguous: "Similar characters; no decision", unmatched: "Not recognized. Follow the standard shape or record your writing.",
  candidates: "Similar candidates", scoreHint: "Similarity is a trajectory matching score, not recognition accuracy.",
  builtin: "Standard", custom: "Personal", standards: "View standard shapes for all 36 characters",
  standardHint: "Choose a character to preview. A hollow circle marks the start; a filled circle marks the end. Some letters retrace existing lines in one continuous hold. Digit 0 is narrower than letter O; I has top and bottom bars, and 1 starts with a slanted line.",
  loading: "Loading gesture settings…", retry: "Retry", browser: "Use the s-Aura desktop app for global capture.",
};

function GesturePreview({ points, label, compact = false }: { points: GesturePoint[]; label: string; compact?: boolean }) {
  const valid = points.filter(point => Number.isFinite(point.x) && Number.isFinite(point.y));
  if (!valid.length) return null;
  const width = 320, height = 180, padding = 24;
  const minX = Math.min(...valid.map(point => point.x)), maxX = Math.max(...valid.map(point => point.x));
  const minY = Math.min(...valid.map(point => point.y)), maxY = Math.max(...valid.map(point => point.y));
  const scale = Math.min((width - padding * 2) / Math.max(maxX - minX, 1), (height - padding * 2) / Math.max(maxY - minY, 1));
  const offsetX = (width - (maxX - minX) * scale) / 2, offsetY = (height - (maxY - minY) * scale) / 2;
  const normalized = valid.map(point => ({ x: (point.x - minX) * scale + offsetX, y: (point.y - minY) * scale + offsetY }));
  const first = normalized[0], last = normalized[normalized.length - 1];
  return <svg className={"gesture-preview" + (compact ? " is-compact" : "")} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={label}>
    <polyline points={normalized.map(point => `${point.x},${point.y}`).join(" ")} fill="none" stroke="currentColor" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" />
    <circle cx={first.x} cy={first.y} r="4" fill="var(--panel-soft)" stroke="currentColor" strokeWidth="2" />
    <circle cx={last.x} cy={last.y} r="4" fill="currentColor" />
  </svg>;
}

export function GestureSettings({ english, disabled, desktopHost }: { english: boolean; disabled: boolean; desktopHost: boolean }) {
  const text = english ? en : zh;
  const [snapshot, setSnapshot] = useState<GestureSnapshot | null>(null);
  const [shortcut, setShortcut] = useState("");
  const [label, setLabel] = useState("");
  const [loading, setLoading] = useState(desktopHost);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedCapture, setSavedCapture] = useState<string | null>(null);
  const [reload, setReload] = useState(0);
  const [standardLabel, setStandardLabel] = useState("C");
  const latest = useRef<GestureSnapshot | null>(null);
  const mutation = useRef(false);
  const lifetime = useRef(0);
  const revision = useRef(0);
  const captureRevision = useRef(0);

  const apply = (next: GestureSnapshot) => {
    if (!latest.current || latest.current.shortcut !== next.shortcut) setShortcut(next.shortcut);
    if ((next.capturing && !latest.current?.capturing) || (next.lastCapture && next.lastCapture.id !== latest.current?.lastCapture?.id)) {
      ++captureRevision.current;
      setSavedCapture(null);
      setLabel(next.lastCapture?.recognition.label ?? "");
    }
    latest.current = next;
    setSnapshot(next);
  };

  useEffect(() => {
    const generation = ++lifetime.current;
    let alive = true;
    let unlisten: (() => void) | undefined;
    if (!desktopHost) return () => { alive = false; ++lifetime.current; };
    setLoading(true);
    setError(null);
    void (async () => {
      try {
        const stop = await onGestureStateChanged(next => {
          if (!alive) return;
          ++revision.current;
          apply(next);
        });
        if (!alive) { stop(); return; }
        unlisten = stop;
        const before = revision.current;
        const initial = await getGestureSettings();
        if (alive && before === revision.current) apply(initial);
      } catch (failure) {
        if (alive) setError(String(failure));
      } finally {
        if (alive && generation === lifetime.current) setLoading(false);
      }
    })();
    return () => { alive = false; ++lifetime.current; unlisten?.(); };
  }, [desktopHost, reload]);

  const run = async (action: () => Promise<GestureSnapshot | void>, onSuccess?: () => void) => {
    if (disabled || loading || mutation.current || !desktopHost) return;
    mutation.current = true;
    setBusy(true);
    setError(null);
    const generation = lifetime.current, before = revision.current;
    try {
      const next = await action();
      if (generation !== lifetime.current) return;
      if (next && before === revision.current) apply(next);
      onSuccess?.();
    } catch (failure) {
      if (generation === lifetime.current) setError(String(failure));
    } finally {
      mutation.current = false;
      if (generation === lifetime.current) setBusy(false);
    }
  };

  const capture = snapshot?.lastCapture;
  const recognition = capture?.recognition;
  const standard = snapshot?.standardTemplates.find(item => item.label === standardLabel);
  const blocked = disabled || loading || busy || !snapshot;
  const validLabel = /^[A-Z0-9]$/.test(label);
  const canSave = !blocked && !snapshot?.capturing && !!capture?.points.length && validLabel && savedCapture !== capture.id;
  const status = loading ? text.loading : !snapshot ? text.unavailable : snapshot.capturing ? text.capturing : !snapshot.enabled ? text.disabled
    : capture ? text.complete : snapshot.registered ? text.ready : text.unavailable;
  const seconds = (duration: number) => `${(duration / 1000).toFixed(2)} ${text.seconds}`;

  return <div className="settings-stack gesture-settings" aria-busy={loading || busy}>
    <p className="config-note">{text.firstVersion}</p>
    {!desktopHost && <div className="feature-note" role="status">{text.browser}</div>}
    {(error || snapshot?.error) && <div className="feature-note is-error" role="alert">
      <span>{error || snapshot?.error}</span>
      {!snapshot && <Button className="gesture-retry" size="small" disabled={disabled || loading || busy} onClick={() => setReload(value => value + 1)}>{text.retry}</Button>}
    </div>}
    {loading && <p className="config-note" role="status">{text.loading}</p>}
    <section className="settings-card" aria-labelledby="gesture-shortcut-title">
      <h2 className="card-heading" id="gesture-shortcut-title">{text.shortcutSection}</h2>
      <div className="card-body">
        <div className="setting-row">
          <div className="setting-copy"><span className="setting-label">{text.enable}</span><span className="setting-hint">{text.enableHint}</span></div>
          <div className="setting-control"><Switch checked={snapshot?.enabled ?? false} disabled={blocked || !!snapshot?.capturing} aria-label={text.enable}
            onChange={enabled => void run(() => configureGestures(enabled, latest.current!.shortcut))} /></div>
        </div>
        <form className="shortcut-form" onSubmit={event => {
          event.preventDefault();
          if (!blocked && shortcut.trim()) void run(() => configureGestures(latest.current!.enabled, shortcut.trim()));
        }}>
          <label htmlFor="gesture-shortcut">{text.shortcut}</label>
          <div><ShortcutInput id="gesture-shortcut" value={shortcut} disabled={blocked || !!snapshot?.capturing} english={english} onChange={setShortcut} onInvalid={() => setError(text.invalidShortcut)} />
            <Button htmlType="submit" type="primary" disabled={blocked || !!snapshot?.capturing || !shortcut.trim() || shortcut.trim() === snapshot?.shortcut}>{text.saveShortcut}</Button></div>
        </form>
        <p className="card-description">{text.shortcutHint}</p>
        <div className={"gesture-status" + (snapshot?.capturing ? " is-capturing" : snapshot?.registered ? " is-ready" : "")} role="status">
          <span className="gesture-status-dot" aria-hidden="true" /><span>{status}</span>
        </div>
        <ol className="gesture-instructions">
          <li>{text.instructionHold} <kbd>{snapshot?.shortcut || "Ctrl+Alt+G"}</kbd> {text.instructionDraw}</li>
          <li>{text.instructionRelease}</li><li>{text.instructionSave}</li>
        </ol>
      </div>
    </section>
    <section className="settings-card" aria-labelledby="gesture-capture-title">
      <h2 className="card-heading" id="gesture-capture-title">{text.captureSection}</h2>
      <div className="card-body">
        <div className="gesture-preview-frame" style={{ marginTop: 14 }}>
          {snapshot?.capturing ? <div className="gesture-preview-empty" role="status">{text.activeCapture}</div> : capture?.points.length
            ? <GesturePreview points={capture.points} label={text.preview} /> : <div className="gesture-preview-empty">{text.emptyCapture}</div>}
        </div>
        {capture && !snapshot?.capturing && <div className="gesture-preview-meta"><span>{capture.points.length} {text.points}</span><span>{seconds(capture.durationMs)}</span></div>}
        {recognition && !snapshot?.capturing && <div className={"gesture-recognition " + recognition.status} role="status">
          {recognition.status === "matched" ? <><span>{text.recognized}</span><strong className="gesture-recognized-label">{recognition.label}</strong></>
            : <strong>{recognition.status === "ambiguous" ? text.ambiguous : text.unmatched}</strong>}
          <div className="gesture-candidates"><span>{text.candidates}</span>{recognition.candidates.map(candidate =>
            <span key={candidate.label} title={text.scoreHint}><b>{candidate.label}</b> {candidate.score} · {candidate.source === "custom" ? text.custom : text.builtin}</span>
          )}</div>
          <small>{text.scoreHint}</small>
        </div>}
        <form className="gesture-save-form" style={{ marginTop: capture ? undefined : 14 }} onSubmit={event => {
          event.preventDefault();
          if (canSave && capture) {
            const before = captureRevision.current;
            void run(() => saveGestureTemplate(capture.id, label), () => {
              if (before === captureRevision.current) setSavedCapture(capture.id);
            });
          }
        }}>
          <div className="gesture-save-label"><label htmlFor="gesture-label">{text.label}</label>
            <Input id="gesture-label" value={label} maxLength={1} autoComplete="off" spellCheck={false} placeholder={text.labelHint}
              disabled={blocked || !!snapshot?.capturing || !capture} aria-invalid={!!label && !validLabel}
              onChange={event => setLabel(event.target.value.toUpperCase())} /></div>
          <Button htmlType="submit" type="primary" disabled={!canSave}>{text.saveTemplate}</Button>
          {snapshot?.capturing && <Button htmlType="button" disabled={disabled || busy} onClick={() => void run(cancelGestureCapture)}>{text.cancel}</Button>}
        </form>
        <p className="card-description">{text.replacementHint}</p>
        <p className={"gesture-save-status" + (label && !validLabel ? " gesture-error" : "")} role="status">
          {label && !validLabel ? text.invalidLabel : savedCapture ? text.saved : ""}
        </p>
      </div>
    </section>
    <GestureBindings snapshot={snapshot} blocked={blocked} desktopHost={desktopHost} english={english} run={run} />
    <section className="settings-card gesture-standards">
      <div className="card-body"><details>
        <summary>{text.standards}</summary>
        <p className="card-description">{text.standardHint}</p>
        <div className="gesture-standard-grid">{snapshot?.standardTemplates.map(template =>
          <button type="button" key={template.label} aria-pressed={template.label === standardLabel} onClick={() => setStandardLabel(template.label)}>{template.label}</button>
        )}</div>
        {standard && <div className="gesture-standard-preview"><strong>{standard.label}</strong><GesturePreview points={standard.points} label={`${standard.label} · ${text.builtin}`} /></div>}
      </details></div>
    </section>
    <section className="settings-card" aria-labelledby="gesture-templates-title">
      <h2 className="card-heading gesture-list-heading" id="gesture-templates-title">{text.templates}<span>{snapshot?.templates.length ?? 0}</span></h2>
      <div className="card-body">
        {snapshot?.templates.length ? <ul className="gesture-template-list">{snapshot.templates.map(template => <li className="gesture-template" key={template.id}>
          <strong>{template.label}</strong><GesturePreview points={template.points} compact label={`${template.label} · ${text.preview}`} />
          <small>{template.points.length} {text.points} · {seconds(template.durationMs)}</small>
        </li>)}</ul> : <p className="card-description">{text.emptyTemplates}</p>}
      </div>
    </section>
  </div>;
}
