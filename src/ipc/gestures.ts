import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface GesturePoint { x: number; y: number; t: number; }
export interface GestureRecognition {
  status: "matched" | "ambiguous" | "unmatched";
  label: string | null;
  candidates: { label: string; score: number; source: "builtin" | "custom" }[];
}
export interface GestureCapture { id: string; points: GesturePoint[]; durationMs: number; recognition: GestureRecognition; }
export interface GestureTemplate { id: string; points: GesturePoint[]; durationMs: number; label: string; createdAt: number; }
export interface GestureBinding { appId: string; appName: string; }
export interface GestureExecution {
  captureId: string; label: string | null; appId: string | null; appName: string | null;
  status: "pending" | "launched" | "switched" | "failed" | "unbound" | "unmatched" | "ambiguous";
  error: string | null;
}
export interface GestureSnapshot {
  enabled: boolean;
  shortcut: string;
  registered: boolean;
  capturing: boolean;
  error: string | null;
  lastCapture: GestureCapture | null;
  templates: GestureTemplate[];
  standardTemplates: GestureTemplate[];
  autoExecute: boolean;
  bindings: Record<string, GestureBinding>;
  lastExecution: GestureExecution | null;
}

export const getGestureSettings = () => invoke<GestureSnapshot>("get_gesture_settings");
export const configureGestures = (enabled: boolean, shortcut: string) =>
  invoke<GestureSnapshot>("configure_gestures", { enabled, shortcut });
export const saveGestureTemplate = (captureId: string, label: string) =>
  invoke<GestureSnapshot>("save_gesture_template", { captureId, label });
export const cancelGestureCapture = () => invoke<void>("cancel_gesture_capture");
export const setGestureAutoExecute = (enabled: boolean) => invoke<GestureSnapshot>("set_gesture_auto_execute", {enabled});
export const setGestureBinding = (label: string, appId: string | null) => invoke<GestureSnapshot>("set_gesture_binding", {label,appId});
export const onGestureStateChanged = (callback: (snapshot: GestureSnapshot) => void) =>
  listen<GestureSnapshot>("gesture-state-changed", event => callback(event.payload));
