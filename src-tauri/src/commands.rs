//! Tauri IPC commands（契约见架构文档 §5.1）。

use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::config::{
    ConfigState, DesktopItem, Layout, MonitorInfo, Rule, Settings,
};
use crate::desktop::{click_through, fences::FenceWindows, icons_layer};
use crate::shell::ShellHandle;
use crate::watcher::DesktopModel;

// ---------- 桌面接管（T1） ----------

#[tauri::command]
pub async fn choose_archive_folder()->Result<Option<String>,String>{
    tauri::async_runtime::spawn_blocking(crate::shell::choose_archive_directory).await.map_err(|e|e.to_string())
}
#[tauri::command]
pub async fn preview_archive(app:AppHandle,root:String)->Result<crate::archive::ArchivePlan,String>{
    tauri::async_runtime::spawn_blocking(move||{
        let items=app.state::<ShellHandle>().list_items_checked(false)?;
        let rules=app.state::<ConfigState>().rules.lock().clone();
        let roots=crate::shell::desktop_dirs().into_iter().map(|d|crate::archive::identity::canonical_directory(&d)).collect::<Result<Vec<_>,_>>()?;
        if roots.is_empty(){return Err("Desktop folders are unavailable".into());}
        app.state::<crate::archive::ArchiveState>().preview(std::path::Path::new(&root),&items,&rules,&roots)
    }).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn execute_archive(app:AppHandle,plan_id:String,excluded_ids:Vec<String>)->Result<crate::archive::ArchiveHistoryEntry,String>{
    tauri::async_runtime::spawn_blocking(move||app.state::<crate::archive::ArchiveState>().execute(&plan_id,&excluded_ids,|progress|{let _=app.emit("physical-archive-progress",progress);})).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn archive_history(app:AppHandle)->Result<Vec<crate::archive::ArchiveHistoryEntry>,String>{
    tauri::async_runtime::spawn_blocking(move||app.state::<crate::archive::ArchiveState>().history()).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn undo_archive(app:AppHandle,operation_id:String)->Result<crate::archive::ArchiveHistoryEntry,String>{
    tauri::async_runtime::spawn_blocking(move||app.state::<crate::archive::ArchiveState>().undo(&operation_id,|progress|{let _=app.emit("physical-archive-progress",progress);})).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn recover_archive(app:AppHandle,operation_id:String)->Result<crate::archive::ArchiveHistoryEntry,String>{
    tauri::async_runtime::spawn_blocking(move||app.state::<crate::archive::ArchiveState>().recover(&operation_id)).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub async fn preview_organization() -> Result<crate::native::organization::OrganizationPlan,String> {
    tauri::async_runtime::spawn_blocking(crate::native::preview_organization).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn apply_organization(plan_id:String,excluded_ids:Option<Vec<String>>) -> Result<crate::native::organization::OrganizationOutcome,String> {
    tauri::async_runtime::spawn_blocking(move||crate::native::apply_organization(plan_id,excluded_ids.unwrap_or_default())).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub async fn undo_organization(operation_id:String) -> Result<(),String> {
    tauri::async_runtime::spawn_blocking(move||crate::native::undo_organization(operation_id)).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub fn desktop_take_over(app: AppHandle) -> Result<(), String> {
    if !app.state::<ConfigState>().settings.lock().desktop_enabled {
        return Err("桌面整理已关闭，请在总体设置中开启".into());
    }
    if !app.state::<ConfigState>().settings.lock().auto_arrange && !crate::native::is_active() {
        return Err("手动桌面模式需要原生渲染引擎".into());
    }
    icons_layer::hide()
}

#[tauri::command]
pub fn desktop_restore() {
    icons_layer::show();
}

/// 前端栅栏布局变化时上报可交互矩形（CSS px，窗口内坐标）。
#[tauri::command]
pub fn set_interactive_regions(window: tauri::WebviewWindow, rects: Vec<click_through::Rect>) {
    click_through::update_regions(window.label(), rects);
}

/// 栅栏层窗口查询自己所属的显示器。
#[tauri::command]
pub fn get_window_monitor(
    window: tauri::WebviewWindow,
    fences: State<FenceWindows>,
) -> Option<MonitorInfo> {
    fences
        .0
        .lock()
        .iter()
        .find(|(label, _)| label == window.label())
        .map(|(_, info)| info.clone())
}

#[tauri::command]
pub fn load_settings(state: State<ConfigState>) -> Settings {
    state.settings.lock().clone()
}

#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<ConfigState>,
    settings: Settings,
) -> Result<(), String> {
    let prev = state.settings.lock().clone();
    let mut settings = settings;
    if !matches!(settings.theme_preset.as_str(), "system" | "light" | "dark" | "black" | "colorful") {
        return Err("不支持的主题".into());
    }
    if settings.desktop_enabled && prev.auto_arrange && !settings.auto_arrange {
        if !crate::native::is_active() { return Err("手动桌面模式需要原生渲染引擎".into()); }
        // 成功读取真实位置后才保存模式，失败保持原选择与布局。
        let shell = app.state::<ShellHandle>();
        let snapshot = shell.desktop_snapshot()?;
        let layout = state.layout.lock().clone();
        let assigned: std::collections::HashSet<&str> = layout.monitors.values().flat_map(|m| m.fences.iter())
            .filter(|f| f.portal_path.is_none()).flat_map(|f| f.items.iter().map(String::as_str)).collect();
        if shell.list_items(settings.manage_system_icons).iter().any(|item| !assigned.contains(item.id.as_str())
            && !snapshot.positions.keys().any(|id| id.eq_ignore_ascii_case(&item.id))) {
            return Err("桌面图标位置尚未就绪，请稍后再关闭自动整理".into());
        }
    }
    // v1.1：last_update_check 由后端静默检查线程维护，防止设置窗口的
    // 过期副本回写导致 24h 节流失效（审计 v1.1 #5，单调不回退）
    if settings.last_update_check < prev.last_update_check {
        settings.last_update_check = prev.last_update_check;
    }
    let search_changed = prev.search_enabled != settings.search_enabled;
    if search_changed {
        app.state::<crate::search_window::SearchHotkeyState>().set_enabled(settings.search_enabled)?;
    }
    if let Err(error) = state.save_settings(settings.clone()) {
        if search_changed {
            let _ = app.state::<crate::search_window::SearchHotkeyState>().set_enabled(prev.search_enabled);
        }
        return Err(error);
    }
    if search_changed && !settings.search_enabled {
        if let Some(window) = app.get_webview_window("search") { let _ = window.close(); }
    }
    if search_changed && settings.search_enabled { crate::launcher::start_refresh(app.clone()); }
    if prev.desktop_enabled != settings.desktop_enabled {
        crate::tray::set_desktop_enabled(&app, settings.desktop_enabled);
        if settings.desktop_enabled && !crate::native::is_active() {
            let handle = app.clone();
            app.run_on_main_thread(move || {
                if let Err(error) = crate::desktop::fences::create_all(&handle) {
                    tracing::error!(%error, "enable webview desktop failed");
                    icons_layer::show();
                }
            }).map_err(|error| error.to_string())?;
        }
    }
    if prev.autostart != settings.autostart {
        crate::autostart::set_autostart(settings.autostart)?;
    }
    if prev.language != settings.language || search_changed || prev.desktop_enabled != settings.desktop_enabled {
        crate::tray::refresh_labels(&app);
    }
    crate::native::notify(crate::native::NativeEvent::Settings(settings.clone()));
    let _ = app.emit("settings-changed", settings);
    Ok(())
}

#[tauri::command]
pub fn load_rules(state: State<ConfigState>) -> Vec<Rule> {
    state.rules.lock().clone()
}

#[tauri::command]
pub fn save_rules(
    app: AppHandle,
    state: State<ConfigState>,
    rules: Vec<Rule>,
) -> Result<(), String> {
    state.save_rules(rules.clone())?;
    crate::native::notify(crate::native::NativeEvent::Rules(rules.clone()));
    let _ = app.emit("rules-changed", rules);
    Ok(())
}

/// 恢复默认分类规则（T5-2）。
#[tauri::command]
pub fn restore_default_rules(
    app: AppHandle,
    state: State<ConfigState>,
) -> Result<Vec<Rule>, String> {
    let defaults = crate::config::default_rules();
    state.save_rules(defaults.clone())?;
    crate::native::notify(crate::native::NativeEvent::Rules(defaults.clone()));
    let _ = app.emit("rules-changed", defaults.clone());
    Ok(defaults)
}

#[tauri::command]
pub fn load_layout(state: State<ConfigState>) -> Layout {
    state.layout.lock().clone()
}

#[tauri::command]
pub fn save_layout(state: State<ConfigState>, layout: Layout) -> Result<(), String> {
    state.save_layout(layout)
}

/// 按显示器合并保存布局（T3/T4，多屏窗口并发安全；retire 清退孤儿分区）。
#[tauri::command]
pub fn save_monitor_layout(
    window: tauri::WebviewWindow,
    state: State<ConfigState>,
    fingerprint: String,
    monitor: crate::config::MonitorLayout,
    unassigned_fence_id: Option<String>,
    retire: Option<Vec<String>>,
) -> Result<(), String> {
    let matches_monitor = window.app_handle().state::<FenceWindows>().0.lock().iter()
        .any(|(label, info)| label == window.label() && info.fingerprint == fingerprint);
    if !matches_monitor { return Err("layout fingerprint does not belong to this window".into()); }
    // 查询失败必须拒绝保存，不能把未知拓扑当成全部离线。
    let live_monitors = list_monitors(window.app_handle().clone())?;
    // 默认栏由当前主屏拥有；不能信任前端快照里自报的默认 ID 或主屏身份。
    let can_set_default = live_monitors.iter().any(|info| info.fingerprint == fingerprint && info.is_primary);
    let online = live_monitors.into_iter().map(|monitor| monitor.fingerprint).collect();
    let summary: Vec<(String, usize)> = monitor
        .fences
        .iter()
        .map(|f| (f.title.clone(), f.items.len()))
        .collect();
    tracing::debug!(?fingerprint, ?summary, "save_monitor_layout");
    // WIN-01：授权 lease 覆盖完整提交；锁内不能做窗口查询或其他可重入调用。
    crate::desktop::fences::with_layout_write(window.label(), || {
        state.save_webview_monitor_layout(
            fingerprint,
            monitor,
            unassigned_fence_id,
            can_set_default,
            retire.unwrap_or_default(),
            &online,
        )
    })
}

/// 枚举全部桌面项（T2-1）：文件项 + 虚拟项，同时刷新 watcher 共享快照。
#[tauri::command]
pub fn list_desktop_items(
    shell: State<ShellHandle>,
    model: State<std::sync::Arc<DesktopModel>>,
    config: State<ConfigState>,
) -> Vec<DesktopItem> {
    let include_virtual = config.settings.lock().manage_system_icons;
    let items = shell.list_items(include_virtual);
    crate::watcher::refresh_snapshot(&model, items.clone());
    tracing::debug!(count = items.len(), "list_desktop_items");
    items
}

/// 图标提取（T2-2）：返回 data:image/png;base64 URL。
#[tauri::command]
pub async fn get_icon(shell: State<'_,ShellHandle>, id: String, size: u32) -> Result<String, String> {
    let shell=shell.inner().clone();
    tauri::async_runtime::spawn_blocking(move||shell.get_icon(id,size.clamp(16,256))).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub fn launch_item(shell: State<ShellHandle>, id: String) -> Result<(), String> {
    shell.launch(id)
}

#[tauri::command]
pub fn rename_item(
    shell: State<ShellHandle>,
    id: String,
    new_name: String,
) -> Result<String, String> {
    shell.rename(id, new_name)
}

#[tauri::command]
pub fn delete_items(shell: State<ShellHandle>, ids: Vec<String>) -> Result<(), String> {
    shell.delete(ids)
}

/// 原生右键菜单（T2-4）。(x, y) 为窗口内 CSS 坐标，转换为物理屏幕坐标。
#[tauri::command]
pub fn show_context_menu(
    window: tauri::WebviewWindow,
    shell: State<ShellHandle>,
    ids: Vec<String>,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let (sx, sy) = css_to_screen(&window, x, y)?;
    shell.context_menu(ids, sx, sy);
    Ok(())
}

/// 发起系统级 OLE 拖出（T3-7）。
#[tauri::command]
pub fn begin_drag_out(shell: State<ShellHandle>, ids: Vec<String>) {
    shell.drag_out(ids);
}

/// 外部文件移入桌面目录（T3-7 拖入），返回预计新路径。
#[tauri::command]
pub fn import_files(
    shell: State<ShellHandle>,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    shell.import_files(paths)
}

/// 判断窗口内 (x, y)（CSS 坐标）处最上层可视窗口是否为外部窗口。
#[tauri::command]
pub fn foreign_window_at(
    window: tauri::WebviewWindow,
    x: f64,
    y: f64,
) -> Result<bool, String> {
    let (sx, sy) = css_to_screen(&window, x, y)?;
    Ok(crate::desktop::hit_test::foreign_window_at(sx, sy))
}

fn css_to_screen(window: &tauri::WebviewWindow, x: f64, y: f64) -> Result<(i32, i32), String> {
    let pos = window.outer_position().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    Ok((
        pos.x + (x * scale).round() as i32,
        pos.y + (y * scale).round() as i32,
    ))
}

#[tauri::command]
pub fn list_monitors(app: AppHandle) -> Result<Vec<MonitorInfo>, String> {
    let primary_name = app
        .primary_monitor()
        .map_err(|e| e.to_string())?
        .and_then(|m| m.name().cloned());
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    Ok(monitors
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let name = m
                .name()
                .cloned()
                .unwrap_or_else(|| format!("monitor-{i}"));
            let size = m.size();
            let pos = m.position();
            MonitorInfo {
                id: name.clone(),
                fingerprint: format!("{name}|{}x{}", size.width, size.height),
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                scale_factor: m.scale_factor(),
                is_primary: Some(&name) == primary_name.as_ref(),
            }
        })
        .collect())
}

#[tauri::command]
pub async fn open_settings(app: AppHandle, section: Option<String>) -> Result<(), String> {
    crate::settings_window::open(app, section.unwrap_or_else(|| "general".into())).await
}

#[tauri::command]
pub fn open_onboarding(app: AppHandle) -> Result<(), String> {
    open_or_focus(&app, "onboarding", "onboarding.html", 640.0, 520.0)
}

/// 开机自启开关（T5-4）。
#[tauri::command]
pub fn set_autostart(enable: bool) -> Result<(), String> {
    crate::autostart::set_autostart(enable)
}

/// 完成首次引导（T5-3）：保存规则与设置、应用自启、接管桌面、
/// 可选触发一键整理，最后关闭引导窗口。
#[tauri::command]
pub fn finish_onboarding(
    app: AppHandle,
    state: State<ConfigState>,
    settings: Settings,
    rules: Option<Vec<Rule>>,
    arrange: bool,
) -> Result<(), String> {
    if let Some(r) = rules {
        state.save_rules(r.clone())?;
        crate::native::notify(crate::native::NativeEvent::Rules(r.clone()));
        let _ = app.emit("rules-changed", r);
    }
    state.save_settings(settings.clone())?;
    let _ = crate::autostart::set_autostart(settings.autostart);
    crate::tray::refresh_labels(&app);
    crate::native::notify(crate::native::NativeEvent::Settings(settings.clone()));
    let _ = app.emit("settings-changed", &settings);
    if settings.desktop_enabled && settings.auto_arrange { icons_layer::hide()?; }
    if settings.desktop_enabled && arrange {
        crate::native::notify(crate::native::NativeEvent::Arrange);
        let _ = app.emit("tray-command", serde_json::json!({"action": "arrange"}));
    }
    if let Some(win) = app.get_webview_window("onboarding") {
        let _ = win.close();
    }
    Ok(())
}

fn open_or_focus(
    app: &AppHandle,
    label: &str,
    page: &str,
    w: f64,
    h: f64,
) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(label) {
        win.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }
    WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .title("s-Aura")
        .inner_size(w, h)
        .min_inner_size(if label == "settings" { 560.0 } else { 480.0 }, 420.0)
        .resizable(true)
        .maximizable(true)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

// ---------- 检查更新（v1.1，需求 P1-4） ----------

#[tauri::command]
pub fn get_app_version() -> &'static str {
    crate::update::APP_VERSION
}

/// 手动检查更新（阻塞网络请求放到独立线程，避免占用异步运行时）。
#[tauri::command]
pub async fn check_update(app: AppHandle) -> crate::update::CheckOutcome {
    tauri::async_runtime::spawn_blocking(move || {
        crate::update::check_and_announce(&app, true)
    })
    .await
    .unwrap_or_else(|e| crate::update::CheckOutcome::failed(format!("task join: {e}")))
}

/// 用系统默认浏览器打开链接（仅允许 http/https）。
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    crate::update::open_url_checked(&url)
}
