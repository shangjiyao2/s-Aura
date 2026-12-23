//! 全局手势采集、字符轨迹匹配、个人录制校准与绑定应用执行。
mod builtins;
mod execution;
pub use execution::{GestureBinding, GestureExecution};
mod native;
mod recognizer;
pub use recognizer::GestureRecognition;
#[cfg(test)]
mod tests;

use crate::config::{store, AppDirs};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

const MAX_POINTS: usize = 4096;
const MAX_SAVED_POINTS: usize = 512;
const MAX_DURATION_MS: u64 = 10_000;
const EVENT: &str = "gesture-state-changed";

fn parse_gesture_shortcut(value: &str) -> Result<crate::search_window::ParsedHotkey, String> {
    let parsed = crate::search_window::parse_shortcut(value)?;
    if parsed.key == 0x1B {
        return Err("Esc 用于取消录制，请选择其他手势快捷键".into());
    }
    Ok(parsed)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GesturePoint {
    pub x: f64,
    pub y: f64,
    pub t: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureCapture {
    pub id: String,
    pub points: Vec<GesturePoint>,
    pub duration_ms: u64,
    pub recognition: GestureRecognition,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GestureTemplate {
    pub id: String,
    pub label: String,
    pub points: Vec<GesturePoint>,
    pub duration_ms: u64,
    pub created_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct GestureConfig {
    pub enabled: bool,
    pub shortcut: String,
    pub templates: Vec<GestureTemplate>,
    pub auto_execute: bool,
    pub bindings: BTreeMap<String, GestureBinding>,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            shortcut: "Ctrl+Alt+G".into(),
            templates: Vec::new(),
            auto_execute: false,
            bindings: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct GestureFile {
    version: u32,
    #[serde(flatten)]
    config: GestureConfig,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureSnapshot {
    pub enabled: bool,
    pub shortcut: String,
    pub templates: Vec<GestureTemplate>,
    pub standard_templates: Vec<GestureTemplate>,
    pub registered: bool,
    pub capturing: bool,
    pub error: Option<String>,
    pub last_capture: Option<GestureCapture>,
    pub auto_execute: bool,
    pub bindings: BTreeMap<String, GestureBinding>,
    pub last_execution: Option<GestureExecution>,
}

struct Inner {
    config: GestureConfig,
    standard_templates: Vec<GestureTemplate>,
    recognizer: Arc<recognizer::Recognizer>,
    registered: bool,
    capturing: bool,
    error: Option<String>,
    last_capture: Option<GestureCapture>,
    last_execution: Option<GestureExecution>,
    execution_epoch: u64,
}

#[derive(Clone)]
pub struct GestureState {
    inner: Arc<Mutex<Inner>>,
    path: Arc<PathBuf>,
    runtime: Arc<Mutex<Option<native::Runtime>>>,
    app: Arc<Mutex<Option<AppHandle>>>,
}

impl GestureState {
    pub fn load(dirs: &AppDirs) -> Self {
        let path = dirs.config.join("gestures.json");
        let file = store::load_or(&path, || GestureFile {
            version: 1,
            config: GestureConfig::default(),
        });
        let mut config = if file.version == 1 {
            file.config
        } else {
            GestureConfig::default()
        };
        let mut error = None;
        match parse_gesture_shortcut(&config.shortcut) {
            Ok(parsed) => config.shortcut = parsed.shortcut,
            Err(reason) => {
                config.enabled = false;
                config.shortcut = GestureConfig::default().shortcut;
                error = Some(format!("手势快捷键配置无效，已关闭手势：{reason}"));
            }
        }
        let mut labels = std::collections::HashSet::new();
        config.templates.retain(|template| {
            normalize_label(&template.label).is_ok_and(|label| label == template.label)
                && !template.id.is_empty()
                && template.id.len() <= 80
                && template.points.len() <= MAX_SAVED_POINTS
                && validate_points(&template.points, template.duration_ms).is_ok()
                && labels.insert(template.label.clone())
        });
        config.templates.truncate(36);
        config.bindings.retain(|label, binding| {
            normalize_label(label).is_ok_and(|normalized| normalized == *label)
                && !binding.app_id.is_empty()
                && binding.app_id.len() <= 80
                && !binding.app_name.trim().is_empty()
                && binding.app_name.len() <= 2048
        });
        let standard_templates = builtins::standard_templates();
        let recognizer = Arc::new(recognizer::Recognizer::new(
            &standard_templates,
            &config.templates,
        ));
        Self {
            inner: Arc::new(Mutex::new(Inner {
                config,
                standard_templates,
                recognizer,
                registered: false,
                capturing: false,
                error,
                last_capture: None,
                last_execution: None,
                execution_epoch: 0,
            })),
            path: Arc::new(path),
            runtime: Arc::new(Mutex::new(None)),
            app: Arc::new(Mutex::new(None)),
        }
    }

    pub fn start(&self, app: AppHandle) {
        *self.app.lock() = Some(app.clone());
        let mut runtime = self.runtime.lock();
        if runtime.is_some() {
            return;
        }
        if self.config().enabled {
            if let Some(launcher) = app.try_state::<crate::launcher::LauncherState>() {
                launcher.start_refresh(app.clone());
            }
        }
        match native::Runtime::start(app, self.clone()) {
            Ok(worker) => *runtime = Some(worker),
            Err(error) => self.set_registration(false, Some(error)),
        }
    }

    pub fn shutdown(&self) {
        self.inner.lock().execution_epoch += 1;
        self.runtime.lock().take();
        self.app.lock().take();
    }

    pub fn config(&self) -> GestureConfig {
        self.inner.lock().config.clone()
    }

    pub fn snapshot(&self) -> GestureSnapshot {
        let inner = self.inner.lock();
        GestureSnapshot {
            enabled: inner.config.enabled,
            shortcut: inner.config.shortcut.clone(),
            templates: inner.config.templates.clone(),
            standard_templates: inner.standard_templates.clone(),
            registered: inner.registered,
            capturing: inner.capturing,
            error: inner.error.clone(),
            last_capture: inner.last_capture.clone(),
            auto_execute: inner.config.auto_execute,
            bindings: inner.config.bindings.clone(),
            last_execution: inner.last_execution.clone(),
        }
    }

    fn emit(&self) {
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit_to("settings", EVENT, self.snapshot());
        }
    }

    /// 原生注册线程调用；只更新开关和快捷键，保留并发保存的手势。
    pub fn commit_config(&self, next: &GestureConfig) -> Result<(), String> {
        let parsed = parse_gesture_shortcut(&next.shortcut)?;
        let mut inner = self.inner.lock();
        let mut config = inner.config.clone();
        config.enabled = next.enabled;
        config.shortcut = parsed.shortcut;
        store::atomic_save(
            &self.path,
            &GestureFile {
                version: 1,
                config: config.clone(),
            },
        )?;
        inner.config = config;
        inner.execution_epoch += 1;
        inner.last_execution = None;
        Ok(())
    }

    pub fn set_registration(&self, registered: bool, error: Option<String>) {
        {
            let mut inner = self.inner.lock();
            inner.registered = registered;
            inner.error = error;
        }
        self.emit();
    }

    pub fn capture_started(&self) {
        {
            let mut inner = self.inner.lock();
            inner.capturing = true;
            inner.execution_epoch += 1;
            inner.last_execution = None;
            inner.last_capture = None;
            inner.error = None;
        }
        self.emit();
    }

    pub fn capture_finished(&self, points: Vec<GesturePoint>, duration_ms: u64) {
        // 匹配在原生工作线程中执行，避免持有设置锁进行点云计算。
        let result = validate_points(&points, duration_ms).map(|()| {
            let recognizer = self.inner.lock().recognizer.clone();
            recognizer.recognize(&points)
        });
        {
            let mut inner = self.inner.lock();
            inner.capturing = false;
            match result {
                Ok(recognition) => {
                    inner.last_capture = Some(GestureCapture {
                        id: uuid::Uuid::new_v4().to_string(),
                        points,
                        duration_ms,
                        recognition,
                    });
                    inner.error = None;
                }
                Err(error) => {
                    inner.last_capture = None;
                    inner.error = Some(error);
                }
            }
        }
        self.schedule_execution();
        self.emit();
    }

    pub fn capture_cancelled(&self, reason: &str) {
        {
            let mut inner = self.inner.lock();
            inner.capturing = false;
            inner.execution_epoch += 1;
            inner.last_execution = None;
            inner.last_capture = None;
            inner.error = Some(reason.into());
        }
        self.emit();
    }

    fn schedule_execution(&self) {
        let (action, epoch) = {
            let mut inner = self.inner.lock();
            let action = inner
                .last_capture
                .as_ref()
                .and_then(|capture| execution::plan(&inner.config, inner.registered, capture));
            inner.last_execution = action.clone();
            (action, inner.execution_epoch)
        };
        let Some(action) = action.filter(|action| action.status == "pending") else {
            return;
        };
        self.emit();
        let app = self.app.lock().clone();
        let state = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            {
                let inner = state.inner.lock();
                if inner.execution_epoch != epoch
                    || !inner.config.enabled
                    || !inner.config.auto_execute
                {
                    return;
                }
            }
            let result = match app {
                Some(app) => match app.try_state::<crate::launcher::LauncherState>() {
                    Some(launcher) => {
                        let result =
                            launcher.activate_app(action.app_id.as_deref().unwrap_or_default());
                        if result.is_ok() {
                            let _ = app.emit("launcher-apps-changed", launcher.snapshot());
                        }
                        result
                    }
                    None => Err("应用目录不可用，请重启 s-Aura".into()),
                },
                None => Err("程序正在退出，未执行应用操作".into()),
            };
            {
                let mut inner = state.inner.lock();
                if inner.execution_epoch != epoch {
                    return;
                }
                if let Some(current) = inner
                    .last_execution
                    .as_mut()
                    .filter(|current| current.capture_id == action.capture_id)
                {
                    match result {
                        Ok(status) => {
                            current.status = status;
                            current.error = None;
                        }
                        Err(error) => {
                            current.status = "failed".into();
                            current.error = Some(error);
                        }
                    }
                }
            }
            state.emit();
        });
    }

    fn set_auto_execute(&self, enabled: bool) -> Result<GestureSnapshot, String> {
        {
            let mut inner = self.inner.lock();
            let mut config = inner.config.clone();
            config.auto_execute = enabled;
            store::atomic_save(
                &self.path,
                &GestureFile {
                    version: 1,
                    config: config.clone(),
                },
            )?;
            inner.config = config;
            inner.execution_epoch += 1;
            inner.last_execution = None;
        }
        self.emit();
        Ok(self.snapshot())
    }

    fn set_binding(
        &self,
        label: &str,
        binding: Option<GestureBinding>,
    ) -> Result<GestureSnapshot, String> {
        let label = normalize_label(label)?;
        if binding.as_ref().is_some_and(|item| {
            item.app_id.is_empty()
                || item.app_id.len() > 80
                || item.app_name.trim().is_empty()
                || item.app_name.len() > 2048
        }) {
            return Err("应用绑定数据无效".into());
        }
        {
            let mut inner = self.inner.lock();
            let mut config = inner.config.clone();
            if let Some(binding) = binding {
                config.bindings.insert(label, binding);
            } else {
                config.bindings.remove(&label);
            }
            store::atomic_save(
                &self.path,
                &GestureFile {
                    version: 1,
                    config: config.clone(),
                },
            )?;
            inner.config = config;
            inner.execution_epoch += 1;
            inner.last_execution = None;
        }
        self.emit();
        Ok(self.snapshot())
    }

    fn configure(&self, enabled: bool, shortcut: String) -> Result<GestureSnapshot, String> {
        let mut config = self.config();
        config.enabled = enabled;
        config.shortcut = parse_gesture_shortcut(&shortcut)?.shortcut;
        self.runtime
            .lock()
            .as_ref()
            .ok_or("手势监听线程不可用，请重启 s-Aura")?
            .configure(config)
    }

    fn cancel(&self) -> Result<(), String> {
        self.runtime
            .lock()
            .as_ref()
            .ok_or("手势监听线程不可用，请重启 s-Aura")?
            .cancel()
    }

    fn save_template(&self, capture_id: &str, label: &str) -> Result<GestureSnapshot, String> {
        let label = normalize_label(label)?;
        {
            let mut inner = self.inner.lock();
            if inner.capturing {
                return Err("请先松开快捷键结束录制".into());
            }
            let capture = inner
                .last_capture
                .as_ref()
                .filter(|capture| capture.id == capture_id)
                .ok_or("这次轨迹已失效，请重新录制")?;
            validate_points(&capture.points, capture.duration_ms)?;
            let template = GestureTemplate {
                id: uuid::Uuid::new_v4().to_string(),
                label: label.clone(),
                points: normalize_points(&capture.points),
                duration_ms: capture.duration_ms,
                created_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            };
            let mut config = inner.config.clone();
            if let Some(existing) = config
                .templates
                .iter_mut()
                .find(|template| template.label == label)
            {
                *existing = template;
            } else {
                config.templates.push(template);
            }
            store::atomic_save(
                &self.path,
                &GestureFile {
                    version: 1,
                    config: config.clone(),
                },
            )?;
            inner.config = config;
            inner.recognizer = Arc::new(recognizer::Recognizer::new(
                &inner.standard_templates,
                &inner.config.templates,
            ));
            inner.last_capture = None;
            inner.error = None;
        }
        self.emit();
        Ok(self.snapshot())
    }
}

fn normalize_label(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.len() != 1 || !value.as_bytes()[0].is_ascii_alphanumeric() {
        return Err("手势名称只能是一个英文字母 A–Z 或数字 0–9".into());
    }
    Ok(value.to_ascii_uppercase())
}

fn validate_points(points: &[GesturePoint], duration_ms: u64) -> Result<(), String> {
    if points.len() < 2 {
        return Err("轨迹太短，请移动鼠标画出完整手势".into());
    }
    if points.len() > MAX_POINTS || duration_ms > MAX_DURATION_MS {
        return Err("轨迹超出录制上限，请重新录制".into());
    }
    if points.iter().any(|p| {
        !p.x.is_finite()
            || !p.y.is_finite()
            || p.x.abs() > 1_000_000.0
            || p.y.abs() > 1_000_000.0
            || p.t > duration_ms
    }) || points.windows(2).any(|pair| pair[0].t > pair[1].t)
    {
        return Err("轨迹数据无效，请重新录制".into());
    }
    let length: f64 = points
        .windows(2)
        .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
        .sum();
    if length < 24.0 {
        return Err("轨迹太短，请移动鼠标画出完整手势".into());
    }
    Ok(())
}

/// 去除屏幕位置、等比缩放并限制存储点数；不旋转，保留字符朝向。
fn normalize_points(points: &[GesturePoint]) -> Vec<GesturePoint> {
    let min_x = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let min_y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_x = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
    let max_y = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
    let scale = 1000.0 / (max_x - min_x).max(max_y - min_y).max(1.0);
    let count = points.len().min(MAX_SAVED_POINTS);
    (0..count)
        .map(|index| {
            let point = &points[index * (points.len() - 1) / (count - 1)];
            GesturePoint {
                x: (point.x - min_x) * scale,
                y: (point.y - min_y) * scale,
                t: point.t,
            }
        })
        .collect()
}

fn authorize(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "settings" {
        Ok(())
    } else {
        Err("此窗口无权配置或保存手势".into())
    }
}

#[tauri::command]
pub fn get_gesture_settings(
    window: WebviewWindow,
    state: State<GestureState>,
) -> Result<GestureSnapshot, String> {
    authorize(&window)?;
    Ok(state.snapshot())
}

#[tauri::command]
pub async fn configure_gestures(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, GestureState>,
    enabled: bool,
    shortcut: String,
) -> Result<GestureSnapshot, String> {
    authorize(&window)?;
    let parsed = parse_gesture_shortcut(&shortcut)?;
    if enabled
        && parsed.shortcut
            == app
                .state::<crate::search_window::SearchHotkeyState>()
                .current_shortcut()
    {
        return Err("手势快捷键不能与全局搜索快捷键相同".into());
    }
    if enabled
        && app
            .state::<crate::search_preferences::SearchPreferencesState>()
            .snapshot()
            .shortcuts
            .values()
            .any(|value| value == &parsed.shortcut)
    {
        return Err("手势快捷键与搜索窗口内快捷键冲突，请选择其他组合".into());
    }
    let state = state.inner().clone();
    let result =
        tauri::async_runtime::spawn_blocking(move || state.configure(enabled, parsed.shortcut))
            .await
            .map_err(|error| error.to_string())??;
    if enabled {
        app.state::<crate::launcher::LauncherState>()
            .start_refresh(app.clone());
    }
    Ok(result)
}

#[tauri::command]
pub async fn set_gesture_auto_execute(
    window: WebviewWindow,
    state: State<'_, GestureState>,
    enabled: bool,
) -> Result<GestureSnapshot, String> {
    authorize(&window)?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.set_auto_execute(enabled))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn set_gesture_binding(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, GestureState>,
    label: String,
    app_id: Option<String>,
) -> Result<GestureSnapshot, String> {
    authorize(&window)?;
    let label = normalize_label(&label)?;
    let binding = match app_id {
        Some(id) => {
            if id.len() > 80 {
                return Err("应用标识无效".into());
            }
            let selected = app
                .state::<crate::launcher::LauncherState>()
                .binding_app(&id)?;
            Some(GestureBinding {
                app_id: selected.id,
                app_name: selected.name,
            })
        }
        None => None,
    };
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.set_binding(&label, binding))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn cancel_gesture_capture(
    window: WebviewWindow,
    state: State<'_, GestureState>,
) -> Result<(), String> {
    authorize(&window)?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.cancel())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn save_gesture_template(
    window: WebviewWindow,
    state: State<'_, GestureState>,
    capture_id: String,
    label: String,
) -> Result<GestureSnapshot, String> {
    authorize(&window)?;
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.save_template(&capture_id, &label))
        .await
        .map_err(|error| error.to_string())?
}
