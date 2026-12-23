//! 独立应用搜索窗口和全局快捷键；快捷键生命周期不依赖 WebView。

use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_APP,
    WM_HOTKEY, WM_QUIT,
};

const CONFIG_MESSAGE: u32 = WM_APP + 81;
const FIRST_ID: i32 = 0x6001;
const SECOND_ID: i32 = 0x6002;

fn default_shortcut() -> String {
    "Ctrl+Alt+Space".into()
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHotkeyStatus {
    pub shortcut: String,
    pub registered: bool,
    pub error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct HotkeyConfig {
    #[serde(default = "default_shortcut")]
    shortcut: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ParsedHotkey {
    pub(crate) shortcut: String,
    pub(crate) modifiers: HOT_KEY_MODIFIERS,
    pub(crate) key: u32,
}

pub(crate) fn parse_shortcut(value: &str) -> Result<ParsedHotkey, String> {
    if value.len() > 80 {
        return Err("快捷键过长".into());
    }
    let mut modifiers = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    let mut key_name = String::new();
    for token in value.split('+').map(str::trim) {
        let upper = token.to_ascii_uppercase();
        let modifier = match upper.as_str() {
            "CTRL" | "CONTROL" => Some(MOD_CONTROL),
            "ALT" => Some(MOD_ALT),
            "SHIFT" => Some(MOD_SHIFT),
            "WIN" | "WINDOWS" | "SUPER" | "META" => {
                return Err("请使用 Ctrl、Alt 或 Shift，Windows 键组合保留给系统".into());
            }
            _ => None,
        };
        if let Some(modifier) = modifier {
            if modifiers.0 & modifier.0 != 0 {
                return Err("快捷键修饰键重复".into());
            }
            modifiers |= modifier;
            continue;
        }
        if key.is_some() {
            return Err("快捷键只能包含一个主键".into());
        }
        let (code, name) = match upper.as_str() {
            "SPACE" | "SPACEBAR" => (0x20, "Space".into()),
            "ENTER" | "RETURN" => (0x0D, "Enter".into()),
            "TAB" => (0x09, "Tab".into()),
            "ESC" | "ESCAPE" => (0x1B, "Escape".into()),
            "F12" => return Err("F12 保留给系统调试器，请选择其他按键".into()),
            _ if upper.len() == 1 && upper.as_bytes()[0].is_ascii_alphanumeric() => {
                (upper.as_bytes()[0] as u32, upper.clone())
            }
            _ if upper.starts_with('F') => {
                let number: u32 = upper[1..].parse().map_err(|_| "不支持的快捷键主键")?;
                if !(1..=24).contains(&number) {
                    return Err("功能键范围为 F1–F24（不包含 F12）".into());
                }
                (0x70 + number - 1, format!("F{number}"))
            }
            _ => return Err("主键支持字母、数字、Space、Enter、Tab、Escape 或功能键".into()),
        };
        key = Some(code);
        key_name = name;
    }
    if modifiers.0 & (MOD_CONTROL.0 | MOD_ALT.0) == 0 {
        return Err("全局快捷键至少需要 Ctrl 或 Alt，避免影响正常输入".into());
    }
    let key = key.ok_or("快捷键缺少主键")?;
    let mut names = Vec::new();
    for (flag, name) in [
        (MOD_CONTROL, "Ctrl"),
        (MOD_ALT, "Alt"),
        (MOD_SHIFT, "Shift"),
    ] {
        if modifiers.0 & flag.0 != 0 {
            names.push(name.to_string());
        }
    }
    names.push(key_name);
    Ok(ParsedHotkey {
        shortcut: names.join("+"),
        modifiers,
        key,
    })
}

struct HotkeyRequest {
    action: HotkeyAction,
    reply: mpsc::Sender<Result<SearchHotkeyStatus, String>>,
}

enum HotkeyAction {
    Configure(ParsedHotkey),
    Enable(bool),
}

struct HotkeyWorker {
    thread_id: u32,
    tx: mpsc::Sender<HotkeyRequest>,
}

impl Drop for HotkeyWorker {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

#[derive(Clone)]
pub struct SearchHotkeyState {
    status: Arc<Mutex<SearchHotkeyStatus>>,
    worker: Arc<Mutex<Option<HotkeyWorker>>>,
    config_path: Arc<PathBuf>,
}

impl SearchHotkeyState {
    pub fn load(dirs: &crate::config::AppDirs) -> Self {
        let config_path = dirs.config.join("search-hotkey.json");
        let config = crate::config::store::load_or(&config_path, || HotkeyConfig {
            shortcut: default_shortcut(),
        });
        let (shortcut, error) = match parse_shortcut(&config.shortcut) {
            Ok(parsed) => (parsed.shortcut, None),
            Err(error) => (default_shortcut(), Some(error)),
        };
        Self {
            status: Arc::new(Mutex::new(SearchHotkeyStatus {
                shortcut,
                registered: false,
                error,
            })),
            worker: Arc::new(Mutex::new(None)),
            config_path: Arc::new(config_path),
        }
    }

    pub fn start(&self, app: AppHandle) {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return;
        }
        let status = self.status.clone();
        let config_path = self.config_path.clone();
        let initially_enabled = app.try_state::<crate::config::ConfigState>()
            .map(|config| config.settings.lock().search_enabled).unwrap_or(true);
        let (tx, rx) = mpsc::channel::<HotkeyRequest>();
        let (ready_tx, ready_rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("s-aura-search-hotkey".into())
            .spawn(move || {
                let mut msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                }
                let thread_id = unsafe { GetCurrentThreadId() };
                if ready_tx.send(thread_id).is_err() {
                    return;
                }
                let parsed = parse_shortcut(&status.lock().shortcut).expect("validated shortcut");
                let mut current_id = None;
                let mut current = parsed;
                let mut enabled = initially_enabled;
                if enabled { match unsafe {
                    RegisterHotKey(
                        None,
                        FIRST_ID,
                        current.modifiers | MOD_NOREPEAT,
                        current.key,
                    )
                } {
                    Ok(()) => {
                        current_id = Some(FIRST_ID);
                        *status.lock() = SearchHotkeyStatus {
                            shortcut: current.shortcut.clone(),
                            registered: true,
                            error: None,
                        };
                    }
                    Err(error) => {
                        status.lock().error = Some(format!("快捷键已被占用或无法注册：{error}"))
                    }
                }}
                loop {
                    let received = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                    if received.0 <= 0 {
                        break;
                    }
                    if msg.message == WM_HOTKEY && current_id == Some(msg.wParam.0 as i32) {
                        if let Err(error) = request_open(&app) {
                            tracing::warn!(%error, "open search from hotkey failed");
                        }
                    } else if msg.message == CONFIG_MESSAGE {
                        for request in rx.try_iter() {
                            let result = match request.action {
                                HotkeyAction::Configure(next) if enabled => replace_registration(
                                    &next, &mut current, &mut current_id, &config_path, &status,
                                ),
                                HotkeyAction::Configure(next) => {
                                    crate::config::store::atomic_save(&config_path, &HotkeyConfig {
                                        shortcut: next.shortcut.clone(),
                                    }).map(|()| {
                                        current = next;
                                        *status.lock() = SearchHotkeyStatus {
                                            shortcut: current.shortcut.clone(), registered: false, error: None,
                                        };
                                        status.lock().clone()
                                    })
                                }
                                HotkeyAction::Enable(next) => {
                                    let result = if next && current_id.is_none() {
                                        unsafe { RegisterHotKey(None, FIRST_ID, current.modifiers | MOD_NOREPEAT, current.key) }
                                            .map(|()| { current_id = Some(FIRST_ID); })
                                            .map_err(|error| format!("快捷键已被占用或无法注册：{error}"))
                                    } else if !next {
                                        match current_id {
                                            Some(id) => unsafe { UnregisterHotKey(None, id) }
                                                .map(|()| { current_id = None; })
                                                .map_err(|error| format!("无法释放搜索快捷键：{error}")),
                                            None => Ok(()),
                                        }
                                    } else { Ok(()) };
                                    result.map(|()| {
                                        enabled = next;
                                        *status.lock() = SearchHotkeyStatus {
                                            shortcut: current.shortcut.clone(), registered: current_id.is_some(), error: None,
                                        };
                                        status.lock().clone()
                                    })
                                }
                            };
                            let _ = request.reply.send(result);
                        }
                    }
                }
                if let Some(id) = current_id {
                    unsafe {
                        let _ = UnregisterHotKey(None, id);
                    }
                }
                status.lock().registered = false;
            });
        if let Err(error) = spawned {
            self.status.lock().error = Some(format!("无法启动快捷键线程：{error}"));
            return;
        }
        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(thread_id) => *worker = Some(HotkeyWorker { thread_id, tx }),
            Err(error) => self.status.lock().error = Some(format!("快捷键线程未就绪：{error}")),
        }
    }

    pub fn shutdown(&self) {
        self.worker.lock().take();
    }

    pub fn current_shortcut(&self) -> String {
        self.status.lock().shortcut.clone()
    }

    #[cfg(test)]
    pub(crate) fn dispatch_registered_hotkey_for_test(&self) -> Result<(), String> {
        if !self.status.lock().registered {
            return Err("test shortcut is not registered".into());
        }
        let worker = self.worker.lock();
        let worker = worker.as_ref().ok_or("test hotkey worker is unavailable")?;
        // Only one ID is registered; the other verifies that unrelated hotkey messages are ignored.
        for id in [FIRST_ID, SECOND_ID] {
            unsafe {
                PostThreadMessageW(worker.thread_id, WM_HOTKEY, WPARAM(id as usize), LPARAM(0))
            }
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn set(&self, shortcut: String) -> Result<SearchHotkeyStatus, String> {
        let hotkey = parse_shortcut(&shortcut)?;
        self.request(HotkeyAction::Configure(hotkey))
    }

    pub fn set_enabled(&self, enabled: bool) -> Result<SearchHotkeyStatus, String> {
        self.request(HotkeyAction::Enable(enabled))
    }

    fn request(&self, action: HotkeyAction) -> Result<SearchHotkeyStatus, String> {
        let (reply, response) = mpsc::channel();
        {
            let worker = self.worker.lock();
            let worker = worker
                .as_ref()
                .ok_or("快捷键线程不可用，请重新启动 s-Aura")?;
            worker
                .tx
                .send(HotkeyRequest { action, reply })
                .map_err(|_| "快捷键线程已经退出")?;
            unsafe { PostThreadMessageW(worker.thread_id, CONFIG_MESSAGE, WPARAM(0), LPARAM(0)) }
                .map_err(|error| format!("无法提交快捷键设置：{error}"))?;
        }
        response
            .recv()
            .map_err(|_| "快捷键线程未返回设置结果".to_string())?
    }
}

fn replace_registration(
    next: &ParsedHotkey,
    current: &mut ParsedHotkey,
    current_id: &mut Option<i32>,
    config_path: &std::path::Path,
    status: &Mutex<SearchHotkeyStatus>,
) -> Result<SearchHotkeyStatus, String> {
    if current_id.is_some() && current == next {
        return Ok(status.lock().clone());
    }
    let next_id = if *current_id == Some(FIRST_ID) {
        SECOND_ID
    } else {
        FIRST_ID
    };
    unsafe { RegisterHotKey(None, next_id, next.modifiers | MOD_NOREPEAT, next.key) }
        .map_err(|error| format!("快捷键已被占用或无法注册，原设置保留：{error}"))?;
    if let Err(error) = crate::config::store::atomic_save(
        config_path,
        &HotkeyConfig {
            shortcut: next.shortcut.clone(),
        },
    ) {
        unsafe {
            let _ = UnregisterHotKey(None, next_id);
        }
        return Err(error);
    }
    if let Some(old_id) = *current_id {
        if let Err(error) = unsafe { UnregisterHotKey(None, old_id) } {
            unsafe {
                let _ = UnregisterHotKey(None, next_id);
            }
            let rollback = crate::config::store::atomic_save(
                config_path,
                &HotkeyConfig {
                    shortcut: current.shortcut.clone(),
                },
            );
            return Err(format!(
                "无法释放原快捷键：{error}；配置恢复结果：{rollback:?}"
            ));
        }
    }
    *current = next.clone();
    *current_id = Some(next_id);
    let updated = SearchHotkeyStatus {
        shortcut: next.shortcut.clone(),
        registered: true,
        error: None,
    };
    *status.lock() = updated.clone();
    Ok(updated)
}

fn authorize(window: &WebviewWindow) -> Result<(), String> {
    if matches!(window.label(), "search" | "settings") {
        Ok(())
    } else {
        Err("此窗口不能配置应用搜索".into())
    }
}

#[tauri::command]
pub fn get_search_hotkey(
    window: WebviewWindow,
    state: State<SearchHotkeyState>,
) -> Result<SearchHotkeyStatus, String> {
    authorize(&window)?;
    Ok(state.status.lock().clone())
}

#[tauri::command]
pub async fn set_search_hotkey(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, SearchHotkeyState>,
    shortcut: String,
) -> Result<SearchHotkeyStatus, String> {
    authorize(&window)?;
    let parsed = parse_shortcut(&shortcut)?;
    if app.try_state::<crate::gestures::GestureState>().is_some_and(|state| {
        let config = state.config(); config.enabled && config.shortcut == parsed.shortcut
    }) { return Err("全局搜索快捷键不能与已开启的手势快捷键相同".into()); }
    if app.state::<crate::search_preferences::SearchPreferencesState>()
        .snapshot().shortcuts.values().any(|value| value.eq_ignore_ascii_case(&parsed.shortcut)) {
        return Err("全局快捷键与搜索窗口内快捷键冲突，请选择其他组合".into());
    }
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || state.set(shortcut))
        .await
        .map_err(|error| error.to_string())?
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
struct SearchWindowSize {
    width: f64,
    height: f64,
}

impl Default for SearchWindowSize {
    fn default() -> Self {
        Self { width: 760.0, height: 560.0 }
    }
}

impl SearchWindowSize {
    fn valid(self) -> bool {
        self.width.is_finite() && self.height.is_finite()
            && (320.0..=16384.0).contains(&self.width)
            && (380.0..=16384.0).contains(&self.height)
    }

    fn fit(self, width: f64, height: f64) -> Self {
        let size = if self.valid() { self } else { Self::default() };
        Self { width: size.width.min(width), height: size.height.min(height) }
    }
}

struct WindowSizeStore {
    path: PathBuf,
    size: SearchWindowSize,
    saved: SearchWindowSize,
}

impl WindowSizeStore {
    fn save(&mut self) {
        if self.size == self.saved { return; }
        match crate::config::store::atomic_save(&self.path, &self.size) {
            Ok(()) => self.saved = self.size,
            Err(error) => tracing::warn!(%error, "save search window size failed"),
        }
    }
}

fn remember_window_size(window: &WebviewWindow, path: PathBuf, size: SearchWindowSize) {
    let store = Arc::new(Mutex::new(WindowSizeStore { path, size, saved: size }));
    let pending = store.clone();
    let (tx, rx) = mpsc::channel();
    // 拖动期间合并写入，关闭时同步落盘；后台线程只持有尺寸，不持有窗口。
    if let Err(error) = std::thread::Builder::new().name("s-aura-search-size".into()).spawn(move || {
        while rx.recv().is_ok() {
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(250)) {
                    Ok(()) => continue,
                    Err(mpsc::RecvTimeoutError::Timeout) => { pending.lock().save(); break; }
                    Err(mpsc::RecvTimeoutError::Disconnected) => { pending.lock().save(); return; }
                }
            }
        }
        pending.lock().save();
    }) {
        tracing::warn!(%error, "start search window size writer failed");
    }
    let observed = window.clone();
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::Resized(physical) => {
            if observed.is_maximized().unwrap_or(true) || observed.is_minimized().unwrap_or(true) { return; }
            if let Ok(scale) = observed.scale_factor() {
                let logical = physical.to_logical::<f64>(scale);
                let size = SearchWindowSize { width: logical.width.round(), height: logical.height.round() };
                if size.valid() { store.lock().size = size; let _ = tx.send(()); }
            }
        }
        tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => store.lock().save(),
        _ => {}
    });
}

fn show_window(app: &AppHandle) -> Result<(), String> {
    if !app.state::<crate::config::ConfigState>().settings.lock().search_enabled {
        return Err("搜索功能已关闭，请在总体设置中开启".into());
    }
    if let Some(window) = app.get_webview_window("search") {
        window.unminimize().map_err(|error| error.to_string())?;
        window.show().map_err(|error| error.to_string())?;
        window.set_focus().map_err(|error| error.to_string())?;
        let _ = app.emit_to("search", "search-focus-requested", ());
        return Ok(());
    }
    let size_path = app.state::<crate::config::AppDirs>().config.join("search-window.json");
    let saved_size: SearchWindowSize = crate::config::store::load_or(&size_path, SearchWindowSize::default);
    let mut cursor = POINT::default();
    let monitor = if unsafe { GetCursorPos(&mut cursor) }.is_ok() {
        app.monitor_from_point(cursor.x as f64, cursor.y as f64).ok().flatten()
    } else { None }.or_else(|| app.primary_monitor().ok().flatten());
    let size = monitor.as_ref().map(|monitor| {
        let work = monitor.work_area();
        saved_size.fit(work.size.width as f64 / monitor.scale_factor(), work.size.height as f64 / monitor.scale_factor())
    }).unwrap_or_else(|| if saved_size.valid() { saved_size } else { SearchWindowSize::default() });
    let builder = WebviewWindowBuilder::new(app, "search", WebviewUrl::App("search.html".into()))
        .title("s-Aura — 搜索")
        .inner_size(size.width, size.height)
        .min_inner_size(320.0_f64.min(size.width), 380.0_f64.min(size.height))
        .decorations(false)
        .resizable(true)
        .maximizable(true)
        .visible(false);
    #[cfg(test)]
    let builder = if let Ok(port) = std::env::var("SAURA_LAUNCHER_SMOKE_PORT") {
        let builder = builder.additional_browser_args(&format!("--remote-debugging-port={port}"));
        if let Ok(root) = std::env::var("SAURA_LAUNCHER_SMOKE_ROOT") {
            builder.data_directory(PathBuf::from(root).join("webview-data"))
        } else {
            builder
        }
    } else {
        builder
    };
    let window = builder.build().map_err(|error| error.to_string())?;
    let positioned = if let Some(monitor) = monitor {
        let work = monitor.work_area();
        let physical = tauri::LogicalSize::new(size.width, size.height).to_physical::<u32>(monitor.scale_factor());
        let x = work.position.x + work.size.width.saturating_sub(physical.width) as i32 / 2;
        let y = work.position.y + work.size.height.saturating_sub(physical.height) as i32 / 2;
        window.set_position(tauri::PhysicalPosition::new(x, y)).is_ok()
            && window.set_size(physical).is_ok()
    } else { false };
    if !positioned {
        let _ = window.center();
    }
    remember_window_size(&window, size_path, size);
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())
}

pub fn request_open(app: &AppHandle) -> Result<(), String> {
    if !app.state::<crate::config::ConfigState>().settings.lock().search_enabled {
        return Err("搜索功能已关闭，请在总体设置中开启".into());
    }
    let handle = app.clone();
    app.run_on_main_thread(move || {
        if let Err(error) = show_window(&handle) {
            tracing::error!(%error, "open search window failed");
        }
    })
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn open_search(app: AppHandle) -> Result<(), String> {
    let (reply, response) = mpsc::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let _ = reply.send(show_window(&handle));
    })
    .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        response
            .recv()
            .map_err(|_| "搜索窗口未返回创建结果".to_string())?
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_window_size_restores_defaults_and_fits_scaled_work_area() {
        let custom = SearchWindowSize { width: 980.0, height: 720.0 };
        assert_eq!(custom.fit(1920.0, 1080.0), custom);
        assert_eq!(custom.fit(1200.0 / 1.5, 900.0 / 1.5), SearchWindowSize { width: 800.0, height: 600.0 });
        assert_eq!(SearchWindowSize { width: f64::NAN, height: 560.0 }.fit(1920.0, 1080.0), SearchWindowSize::default());
        assert_eq!(SearchWindowSize { width: 0.0, height: 0.0 }.fit(1920.0, 1080.0), SearchWindowSize::default());
        assert_eq!(SearchWindowSize { width: 20000.0, height: 560.0 }.fit(1920.0, 1080.0), SearchWindowSize::default());
        assert_eq!(custom.fit(300.0, 350.0), SearchWindowSize { width: 300.0, height: 350.0 });
    }

    #[test]
    fn search_window_size_persists_and_recovers_after_reopening() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target")
            .join(format!("search-window-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("search-window.json");
        let first = SearchWindowSize { width: 940.0, height: 660.0 };
        let mut store = WindowSizeStore { path: path.clone(), size: first, saved: SearchWindowSize::default() };
        store.save();
        assert_eq!(store.saved, first);
        assert_eq!(crate::config::store::load_or(&path, SearchWindowSize::default), first);
        let second = SearchWindowSize { width: 1100.0, height: 800.0 };
        store.size = second;
        store.save();
        assert_eq!(crate::config::store::load_or(&path, SearchWindowSize::default), second);
        std::fs::write(&path, "invalid JSON").unwrap();
        assert_eq!(crate::config::store::load_or(&path, SearchWindowSize::default), first);
    }

    #[test]
    fn shortcut_canonicalization_preserves_key_and_modifier_semantics() {
        let parsed = parse_shortcut(" shift + aLt + control + k ").unwrap();
        assert_eq!(parsed.shortcut, "Ctrl+Alt+Shift+K");
        assert_eq!(parsed.key, 0x4B);
        assert_eq!(parsed.modifiers, MOD_CONTROL | MOD_ALT | MOD_SHIFT);
        assert_eq!(
            parse_shortcut("alt+spacebar").unwrap().shortcut,
            "Alt+Space"
        );
        assert_eq!(parse_shortcut("Ctrl+F24").unwrap().key, 0x87);
    }

    #[test]
    fn unsafe_or_ambiguous_shortcuts_are_rejected() {
        for shortcut in [
            "Space",
            "Shift+A",
            "Win+Space",
            "Ctrl+F12",
            "Ctrl+Ctrl+A",
            "Ctrl+A+B",
            "Ctrl+",
            "Ctrl+F25",
            "Ctrl++A",
        ] {
            assert!(parse_shortcut(shortcut).is_err(), "accepted {shortcut}");
        }
    }
}
