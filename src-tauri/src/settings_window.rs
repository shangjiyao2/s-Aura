//! 设置窗口共用入口：Windows WebView2 创建不能阻塞同步 IPC 或托盘回调。

use parking_lot::Mutex;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

// 仅在后台线程持有，避免连续点击并发创建同名窗口。
static OPEN_LOCK: Mutex<()> = Mutex::new(());

fn validate_section(section: &str) -> Result<(), String> {
    if matches!(section, "general" | "desktop" | "search" | "gestures" | "appearance" | "about") {
        Ok(())
    } else {
        Err("不支持的设置页面".into())
    }
}

/// 托盘等同步事件只提交任务，不等待 WebView2 初始化。
pub fn request_open(app: &AppHandle, section: &str) -> Result<(), String> {
    validate_section(section)?;
    let handle = app.clone();
    let section = section.to_string();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = open(handle, section).await {
            tracing::error!(%error, "open settings window failed");
        }
    });
    Ok(())
}

/// IPC 等待真实创建结果；阻塞工作移到独立线程，保持窗口消息循环响应。
pub async fn open(app: AppHandle, section: String) -> Result<(), String> {
    validate_section(&section)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = OPEN_LOCK.lock();
        show_window(&app, &section)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn show_window(app: &AppHandle, section: &str) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("settings") {
        window.unminimize().map_err(|error| error.to_string())?;
        window.show().map_err(|error| error.to_string())?;
        window.set_focus().map_err(|error| error.to_string())?;
        return window.emit("settings-section-requested", section).map_err(|error| error.to_string());
    }
    let builder = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App(format!("settings.html?section={section}").into()))
        .title("s-Aura")
        .inner_size(900.0, 680.0)
        .min_inner_size(560.0, 420.0)
        .resizable(true)
        .maximizable(true)
        .center();
    #[cfg(test)]
    let builder = if let Ok(port) = std::env::var("SAURA_LAUNCHER_SMOKE_PORT") {
        let builder = builder.additional_browser_args(&format!("--remote-debugging-port={port}"));
        if let Ok(root) = std::env::var("SAURA_LAUNCHER_SMOKE_ROOT") {
            builder.data_directory(std::path::PathBuf::from(root).join("webview-data"))
        } else {
            builder
        }
    } else {
        builder
    };
    builder.build().map_err(|error| error.to_string())?;
    Ok(())
}
