//! 系统托盘（T5-1，需求 P0-8）：显示/隐藏所有栅栏、一键整理、设置、退出。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::menu::{Menu, MenuItemBuilder, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::desktop::icons_layer;

static FENCES_VISIBLE: AtomicBool = AtomicBool::new(true);
static WAS_TAKEOVER: AtomicBool = AtomicBool::new(false);
static DESKTOP_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn desktop_enabled() -> bool {
    DESKTOP_ENABLED.load(Ordering::SeqCst)
}

/// 功能开关与临时显隐分开；关闭保留布局并恢复系统桌面。
pub fn set_desktop_enabled(app: &AppHandle, enabled: bool) {
    DESKTOP_ENABLED.store(enabled, Ordering::SeqCst);
    FENCES_VISIBLE.store(enabled, Ordering::SeqCst);
    WAS_TAKEOVER.store(false, Ordering::SeqCst);
    if !enabled && !crate::native::is_active() { icons_layer::show(); }
    for (label, win) in app.webview_windows() {
        if !label.starts_with("fence-") { continue; }
        if !enabled { let _ = win.set_enabled(false); let _ = win.hide(); }
    }
}

pub struct TrayLabels {
    pub search: &'static str,
    pub toggle: &'static str,
    pub arrange: &'static str,
    pub new_portal: &'static str,
    pub settings: &'static str,
    pub quit: &'static str,
}

pub fn labels(lang: &str) -> TrayLabels {
    if lang.starts_with("en") {
        TrayLabels {
            search: "Search",
            toggle: "Show/Hide all fences",
            arrange: "Auto arrange",
            new_portal: "New folder portal…",
            settings: "Settings",
            quit: "Quit",
        }
    } else {
        TrayLabels {
            search: "搜索",
            toggle: "显示/隐藏所有栅栏",
            arrange: "一键整理",
            new_portal: "新建文件夹传送门…",
            settings: "设置",
            quit: "退出",
        }
    }
}

pub(crate) fn effective_lang(app: &AppHandle) -> String {
    let lang = app
        .state::<crate::config::ConfigState>()
        .settings
        .lock()
        .language
        .clone();
    if lang == "system" {
        // LANGID 主语言 0x04 = 中文
        let langid = unsafe {
            windows::Win32::Globalization::GetUserDefaultUILanguage()
        };
        return if (langid & 0x3ff) == 0x04 {
            "zh-CN".into()
        } else {
            "en-US".into()
        };
    }
    lang
}

fn build_menu(app: &AppHandle, lang: &str) -> tauri::Result<Menu<Wry>> {
    let l = labels(lang);
    let current = app.state::<crate::config::ConfigState>().settings.lock().clone();
    let search = MenuItemBuilder::with_id("search", l.search).enabled(current.search_enabled).build(app)?;
    let toggle = MenuItemBuilder::with_id("toggle", l.toggle).enabled(current.desktop_enabled).build(app)?;
    let arrange = MenuItemBuilder::with_id("arrange", l.arrange).enabled(current.desktop_enabled).build(app)?;
    // v1.2 文件夹传送门入口（仅原生引擎生效）
    let new_portal = MenuItemBuilder::with_id("new_portal", l.new_portal).enabled(current.desktop_enabled).build(app)?;
    let settings = MenuItemBuilder::with_id("settings", l.settings).build(app)?;
    let quit = MenuItemBuilder::with_id("quit", l.quit).build(app)?;
    // v1.1 检查更新：发现新版本时注入置顶菜单项
    if let Some(info) = crate::update::latest() {
        let label = if lang.starts_with("en") {
            format!("Update available: v{}", info.version)
        } else {
            format!("发现新版本 v{}", info.version)
        };
        let update = MenuItemBuilder::with_id("update", label).build(app)?;
        let sep = PredefinedMenuItem::separator(app)?;
        return Menu::with_items(
            app,
            &[&update, &sep, &search, &toggle, &arrange, &new_portal, &settings, &quit],
        );
    }
    Menu::with_items(app, &[&search, &toggle, &arrange, &new_portal, &settings, &quit])
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let lang = effective_lang(app);
    let menu = build_menu(app, &lang)?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.ico"))?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("s-Aura")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "search" => {
                if let Err(error) = crate::search_window::request_open(app) {
                    tracing::error!(%error, "open search from tray failed");
                }
            }
            "toggle" => toggle_fences(app),
            "arrange" => {
                if !desktop_enabled() { return; }
                crate::native::notify(crate::native::NativeEvent::Arrange);
                let _ = app.emit("tray-command", serde_json::json!({"action": "arrange"}));
            }
            "new_portal" => {
                if !desktop_enabled() { return; }
                // v1.2：shell 线程弹文件夹选择框，结果经原生事件回投（仅原生引擎）
                if crate::native::is_active() {
                    let shell = app.state::<crate::shell::ShellHandle>().inner().clone();
                    shell.pick_folder(crate::native::PickPurpose::NewPortalDefault);
                }
            }
            "settings" => {
                if let Err(error) = crate::settings_window::request_open(app, "general") {
                    tracing::error!(%error, "open settings from tray failed");
                }
            }
            "update" => crate::update::open_latest(app),
            "quit" => {
                icons_layer::show();
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

/// 语言变化时重建托盘菜单文案。
pub fn refresh_labels(app: &AppHandle) {
    let lang = effective_lang(app);
    if let Some(tray) = app.tray_by_id("main") {
        if let Ok(menu) = build_menu(app, &lang) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

/// 托盘"显示/隐藏所有栅栏"（UI 规范 3.6）：隐藏时临时恢复系统图标（回到原生桌面）。
pub fn toggle_fences(app: &AppHandle) {
    toggle_impl(app, true);
}

/// 双击桌面显隐（P1-1）：纯净隐藏——栅栏藏起、系统图标保持隐藏，桌面完全干净。
pub fn toggle_fences_clean(app: &AppHandle) {
    toggle_impl(app, false);
}

fn toggle_impl(app: &AppHandle, restore_icons: bool) {
    if !desktop_enabled() { return; }
    if crate::native::is_active() {
        // 只提交切换意图；原生 UI 线程统一处理栅栏和 Explorer，避免显隐竞态。
        crate::native::notify(crate::native::NativeEvent::ToggleVisibility { restore_icons });
        return;
    }
    let visible = FENCES_VISIBLE.load(Ordering::SeqCst);
    for (label, win) in app.webview_windows() {
        if !label.starts_with("fence-") {
            continue;
        }
        if visible {
            let _ = win.hide();
        } else {
            let _ = win.show();
        }
    }
    if visible {
        // 隐藏栅栏
        if restore_icons {
            WAS_TAKEOVER.store(icons_layer::is_active(), Ordering::SeqCst);
            if icons_layer::is_active() {
                icons_layer::show();
            }
        } else {
            WAS_TAKEOVER.store(false, Ordering::SeqCst);
            if icons_layer::is_native() { let _ = icons_layer::hide(); }
        }
    } else if WAS_TAKEOVER.load(Ordering::SeqCst) {
        // 显示栅栏：仅当隐藏时曾放回过图标才重新接管
        let _ = icons_layer::hide();
    }
    FENCES_VISIBLE.store(!visible, Ordering::SeqCst);
}
