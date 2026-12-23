mod autostart;
mod archive;
mod commands;
mod config;
mod desktop;
mod everything;
mod gestures;
mod logging;
mod launcher;
mod native;
mod search_window;
mod search_preferences;
mod settings_window;
mod shell;
mod tray;
mod update;
mod watcher;
mod webview2;

use tauri::Manager;

/// 内部 helper 入口必须先于路径解析、日志、单实例、桌面接管和全局钩子。
pub fn run_shell_image_helper()->Option<i32>{shell::image_proxy::maybe_run_helper()}

pub fn run_display_diagnostic()->Option<i32>{
    if std::env::args().nth(1).as_deref()!=Some("--saura-display-diagnostic"){return None;}
    Some(match desktop::monitors::capture(){Ok(screens)=>{println!("{}",serde_json::to_string(&screens).unwrap());0},Err(_)=>2})
}

pub fn run_shell_image_diagnostic()->Option<i32>{
    if std::env::args().nth(1).as_deref()!=Some("--saura-shell-image-diagnostic"){return None;}
    let mode=std::env::args().nth(2).unwrap_or_else(||"probe".into());
    let result=shell::image_proxy::diagnostic(&mode);
    Some(if result.is_ok(){0}else{3})
}

pub fn run() {
    let dirs = config::AppDirs::resolve();
    let _log_guard = logging::init(&dirs.logs);
    tracing::info!(config_dir = %dirs.config.display(), "s-Aura starting");

    // WebView2 缺失（Win10 可能）：引导安装后退出（需求 4.2）
    if !webview2::is_installed() {
        tracing::error!("WebView2 runtime missing");
        webview2::prompt_install();
        return;
    }

    let state = config::ConfigState::load(&dirs);
    let archive_state=archive::ArchiveState::new(&dirs);
    let launcher_state = launcher::LauncherState::load(&dirs);
    let search_hotkey = search_window::SearchHotkeyState::load(&dirs);
    let search_preferences = search_preferences::SearchPreferencesState::load(&dirs);
    let gesture_state = gestures::GestureState::load(&dirs);

    // panic 兜底：无论何处崩溃都先恢复系统图标层（需求 R2）
    let default_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        desktop::icons_layer::shutdown();
        default_panic(info);
    }));

    let app = tauri::Builder::default()
        // 单实例守护：二次启动时聚焦已有实例（便携版防多开）
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tracing::info!("second instance blocked");
            if let Some(win) = app.webview_windows().values().next() {
                let _ = win.set_focus();
            }
        }))
        .manage(dirs)
        .manage(state)
        .manage(archive_state)
        .manage(launcher_state)
        .manage(search_hotkey)
        .manage(search_preferences)
        .manage(gesture_state)
        .manage(everything::EverythingState::new())
        .manage(shell::start())
        .manage(std::sync::Arc::new(watcher::DesktopModel::default()))
        .invoke_handler(tauri::generate_handler![
            commands::load_settings,
            commands::save_settings,
            commands::load_rules,
            commands::save_rules,
            commands::restore_default_rules,
            commands::load_layout,
            commands::choose_archive_folder,
            commands::preview_archive,
            commands::execute_archive,
            commands::archive_history,
            commands::undo_archive,
            commands::recover_archive,
            commands::preview_organization,
            commands::apply_organization,
            commands::undo_organization,
            commands::save_layout,
            commands::save_monitor_layout,
            commands::list_desktop_items,
            commands::get_icon,
            commands::launch_item,
            commands::rename_item,
            commands::delete_items,
            commands::show_context_menu,
            commands::begin_drag_out,
            commands::import_files,
            commands::foreign_window_at,
            commands::list_monitors,
            commands::open_settings,
            commands::open_onboarding,
            commands::desktop_take_over,
            commands::desktop_restore,
            commands::set_interactive_regions,
            commands::get_window_monitor,
            commands::set_autostart,
            commands::finish_onboarding,
            commands::get_app_version,
            commands::check_update,
            commands::open_url,
            launcher::launcher_snapshot,
            launcher::refresh_launcher_apps,
            launcher::update_launcher_app,
            launcher::launch_launcher_app,
            launcher::get_launcher_icon,
            launcher::pick_launcher_app,
            search_window::open_search,
            search_window::get_search_hotkey,
            search_window::set_search_hotkey,
            search_preferences::get_search_preferences,
            search_preferences::set_search_scope,
            search_preferences::set_search_shortcuts,
            search_preferences::remember_search,
            search_preferences::remove_recent_search,
            search_preferences::clear_recent_searches,
            gestures::get_gesture_settings,
            gestures::configure_gestures,
            gestures::set_gesture_auto_execute,
            gestures::set_gesture_binding,
            gestures::save_gesture_template,
            gestures::cancel_gesture_capture,
            everything::get_everything_status,
            everything::refresh_quick_search,
            everything::search_everything,
            everything::open_search_file,
            everything::reveal_search_file,
            everything::copy_search_file_path,
            everything::get_search_file_icon,
        ])
        .setup(|app| {
            // 启动自愈：上次异常退出可能遗留隐藏状态，先无条件恢复（需求 R2）
            desktop::icons_layer::show();
            let initial = app.state::<config::ConfigState>().settings.lock().clone();
            tray::set_desktop_enabled(app.handle(), initial.desktop_enabled);

            app.manage(desktop::fences::FenceWindows(parking_lot::Mutex::new(
                Vec::new(),
            )));
            // M2 原生渲染引擎默认启用（T7-9）；SAURA_WEBVIEW=1 回退 WebView 栅栏层
            let native_mode = std::env::var("SAURA_WEBVIEW").as_deref() != Ok("1");
            if native_mode {
                if let Err(e) = native::start(app.handle().clone()) {
                    tracing::error!(error = %e, "native fence engine failed, falling back");
                    desktop::fences::create_all(app.handle())?;
                }
            } else {
                desktop::fences::create_all(app.handle())?;
            }
            desktop::click_through::start(app.handle().clone());
            tray::init(app.handle())?;
            app.state::<search_window::SearchHotkeyState>().start(app.handle().clone());
            app.state::<gestures::GestureState>().start(app.handle().clone());
            if initial.search_enabled { launcher::start_refresh(app.handle().clone()); }

            // v1.1 P1-4：启动静默检查更新（延迟 + 24h 节流，可在设置关闭）
            update::spawn_startup_check(app.handle().clone());

            // 桌面目录监听（T2-3）
            let shell_handle = app.state::<shell::ShellHandle>().inner().clone();
            let model = app
                .state::<std::sync::Arc<watcher::DesktopModel>>()
                .inner()
                .clone();
            watcher::start(app.handle().clone(), shell_handle, model);

            // 已完成引导：启动即接管；首次运行：弹出引导（T5-3）
            let settings = app
                .state::<config::ConfigState>()
                .settings
                .lock()
                .clone();
            if settings.desktop_enabled && settings.onboarded && settings.auto_arrange {
                if let Err(e) = desktop::icons_layer::hide() {
                    tracing::error!(error = %e, "takeover on startup failed");
                }
            } else if !settings.onboarded {
                if let Err(e) = commands::open_onboarding(app.handle().clone()) {
                tracing::error!(error = %e, "open onboarding failed");
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building s-Aura");

    app.run(|app, event| {
        match event {
            // 设置/引导窗口关闭不退出应用（常驻托盘，FIX-011）；
            // 托盘"退出"走 app.exit(0)（code=Some）才放行
            tauri::RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            tauri::RunEvent::Exit => {
                app.state::<everything::EverythingState>().shutdown();
                app.state::<search_window::SearchHotkeyState>().shutdown();
                app.state::<gestures::GestureState>().shutdown();
                // 正常退出路径：恢复系统图标层（需求 R2）
                desktop::icons_layer::shutdown();
            }
            _ => {}
        }
    });
}
