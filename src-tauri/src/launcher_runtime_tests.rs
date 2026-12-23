//! 显式启用的隔离 Wry 联调；不接管桌面，不加载单实例插件，不运行用户应用。

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tauri::Manager;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_SHIFT, VIRTUAL_KEY,
};

fn application_fixture_window() -> Result<windows::Win32::Foundation::HWND, String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle,HWND};
    use windows::Win32::System::Threading::{OpenProcess,QueryFullProcessImageNameW,PROCESS_NAME_FORMAT,PROCESS_QUERY_LIMITED_INFORMATION};
    let receipt=std::fs::read_to_string(std::env::var("SAURA_LAUNCHER_SMOKE_MARKER").map_err(|error|error.to_string())?).map_err(|error|error.to_string())?;
    let raw:usize=receipt.lines().rev().find_map(|line|line.strip_prefix("window=")).ok_or("fixture window is missing")?.parse().map_err(|_|"invalid fixture window")?;
    let expected:u32=receipt.lines().rev().find_map(|line|line.strip_prefix("launch=")).ok_or("fixture process is missing")?.parse().map_err(|_|"invalid fixture process")?;
    let hwnd=HWND(raw as *mut _); let mut pid=0;
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd,Some(&mut pid)); }
    if pid!=expected { return Err("fixture window process changed".into()); }
    let process=unsafe {OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,false,pid)}.map_err(|error|error.to_string())?;
    let mut buffer=vec![0u16;32768];let mut length=buffer.len() as u32;
    let result=unsafe {QueryFullProcessImageNameW(process,PROCESS_NAME_FORMAT(0),PWSTR(buffer.as_mut_ptr()),&mut length)};
    unsafe {let _=CloseHandle(process);}
    result.map_err(|error|error.to_string())?;
    let actual=std::fs::canonicalize(String::from_utf16_lossy(&buffer[..length as usize])).map_err(|error|error.to_string())?;
    let expected=PathBuf::from(std::env::var("SAURA_LAUNCHER_SMOKE_ROOT").unwrap()).join("launcher smoke helper.exe").canonicalize().map_err(|error|error.to_string())?;
    if actual!=expected {return Err("window is not the isolated fixture executable".into());}
    Ok(hwnd)
}

fn real_gesture_sample(handle:&tauri::AppHandle) -> Result<(),String> {
    use windows::Win32::Foundation::{POINT,RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos,GetForegroundWindow,GetWindowRect,SetCursorPos};
    use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext,DPI_AWARENESS_CONTEXT,DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    struct InputGuard{cursor:POINT,dpi:DPI_AWARENESS_CONTEXT}
    fn keys(up:bool)->Result<(),String>{
        let order=if up {vec![0x85,0x10,0x12,0x11]}else{vec![0x11,0x12,0x10,0x85]};
        let inputs:Vec<INPUT>=order.into_iter().map(|key|INPUT{r#type:INPUT_KEYBOARD,Anonymous:INPUT_0{ki:KEYBDINPUT{wVk:VIRTUAL_KEY(key),dwFlags:if up{KEYEVENTF_KEYUP}else{KEYBD_EVENT_FLAGS(0)},..Default::default()}}}).collect();
        if unsafe{SendInput(&inputs,std::mem::size_of::<INPUT>() as i32)}==inputs.len() as u32{Ok(())}else{Err("real fixture input was not accepted".into())}
    }
    impl Drop for InputGuard{fn drop(&mut self){let _=keys(true);unsafe{let _=SetCursorPos(self.cursor.x,self.cursor.y);SetThreadDpiAwarenessContext(self.dpi);}}}
    let window=handle.get_webview_window("settings").ok_or("settings window is missing")?;
    let hwnd=window.hwnd().map_err(|error|error.to_string())?;
    if unsafe{GetForegroundWindow()}!=hwnd{return Err("only send real input to the foreground fixture settings window".into());}
    if [0x11,0x12,0x10,0x85,0x1b].iter().any(|key|unsafe{GetAsyncKeyState(*key)}<0){return Err("release modifier keys before the real gesture fixture".into());}
    let dpi=unsafe{SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)};
    let mut cursor=POINT::default();unsafe{GetCursorPos(&mut cursor)}.map_err(|error|error.to_string())?;
    let _guard=InputGuard{cursor,dpi};
    let mut rect=RECT::default();unsafe{GetWindowRect(hwnd,&mut rect)}.map_err(|error|error.to_string())?;
    let (x,y)=((rect.left+rect.right)/2,(rect.top+rect.bottom)/2);
    unsafe{SetCursorPos(x+70,y-50)}.map_err(|error|error.to_string())?;keys(false)?;
    let state=handle.state::<crate::gestures::GestureState>();
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(2);
    while !state.snapshot().capturing{if std::time::Instant::now()>deadline{return Err("real hotkey did not start capture".into());}std::thread::sleep(std::time::Duration::from_millis(10));}
    for (dx,dy) in [(70,-50),(20,-50),(-20,0),(20,50),(70,50)]{unsafe{SetCursorPos(x+dx,y+dy)}.map_err(|error|error.to_string())?;std::thread::sleep(std::time::Duration::from_millis(50));}
    keys(true)?;
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(2);
    while state.snapshot().capturing{if std::time::Instant::now()>deadline{return Err("real hotkey release did not finish capture".into());}std::thread::sleep(std::time::Duration::from_millis(10));}
    Ok(())
}

#[test]
#[ignore = "opens an isolated search WebView and synthetic launcher fixture; run scripts/test-launcher-runtime.mjs"]
fn isolated_application_search_window() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter("warn,launcher_runtime::everything::operations=debug")
        .with_test_writer()
        .try_init();
    let root = PathBuf::from(
        std::env::var("SAURA_LAUNCHER_SMOKE_ROOT").expect("isolated fixture directory"),
    );
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
        .canonicalize()
        .unwrap();
    assert!(
        root.canonicalize()
            .unwrap()
            .starts_with(workspace.join(".smoke-test")),
        "fixture must stay inside the workspace smoke directory"
    );
    let dirs = crate::config::AppDirs {
        config: root.join("config"),
        cache: root.join("cache"),
        logs: root.join("logs"),
    };
    for directory in [&dirs.config, &dirs.cache, &dirs.logs] {
        std::fs::create_dir_all(directory).unwrap();
    }
    let config = crate::config::ConfigState::load(&dirs);
    let launcher = crate::launcher::LauncherState::load(&dirs);
    if !launcher.snapshot().apps.iter().any(|app| app.name == "搜索联调应用") {
        launcher.add_test_shortcut(&root.join("搜索联调应用.lnk")).unwrap();
    }
    let hotkey = crate::search_window::SearchHotkeyState::load(&dirs);
    let search_preferences = crate::search_preferences::SearchPreferencesState::load(&dirs);
    let gestures = crate::gestures::GestureState::load(&dirs);
    let port: u16 = std::env::var("SAURA_LAUNCHER_CONTROL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let finished = Arc::new(AtomicBool::new(false));
    let control_finished = finished.clone();
    let app = tauri::Builder::default()
        .any_thread()
        .manage(dirs)
        .manage(config)
        .manage(launcher)
        .manage(hotkey)
        .manage(search_preferences)
        .manage(gestures)
        .manage(crate::everything::EverythingState::new())
        .invoke_handler(tauri::generate_handler![
            crate::commands::load_settings,
            crate::commands::save_settings,
            crate::commands::load_rules,
            crate::commands::save_rules,
            crate::commands::restore_default_rules,
            crate::commands::open_settings,
            crate::commands::get_app_version,
            crate::launcher::launcher_snapshot,
            crate::launcher::refresh_launcher_apps,
            crate::launcher::update_launcher_app,
            crate::launcher::launch_launcher_app,
            crate::launcher::get_launcher_icon,
            crate::launcher::pick_launcher_app,
            crate::search_window::get_search_hotkey,
            crate::search_window::set_search_hotkey,
            crate::search_preferences::get_search_preferences,
            crate::search_preferences::set_search_scope,
            crate::search_preferences::set_search_shortcuts,
            crate::search_preferences::remember_search,
            crate::search_preferences::remove_recent_search,
            crate::search_preferences::clear_recent_searches,
            crate::gestures::get_gesture_settings,
            crate::gestures::configure_gestures,
            crate::gestures::set_gesture_auto_execute,
            crate::gestures::set_gesture_binding,
            crate::gestures::save_gesture_template,
            crate::gestures::cancel_gesture_capture,
            crate::everything::get_everything_status,
            crate::everything::refresh_quick_search,
            crate::everything::search_everything,
            crate::everything::open_search_file,
            crate::everything::reveal_search_file,
            crate::everything::copy_search_file_path,
            crate::everything::get_search_file_icon,
        ])
        .setup(move |app| {
            app.state::<crate::search_window::SearchHotkeyState>()
                .start(app.handle().clone());
            app.state::<crate::gestures::GestureState>().start(app.handle().clone());
            if std::env::var("SAURA_LAUNCHER_SMOKE_RESUME").as_deref() != Ok("1") || !app.state::<crate::launcher::LauncherState>().snapshot().ready {
                crate::launcher::start_refresh(app.handle().clone());
            }
            if std::env::var("SAURA_LAUNCHER_SMOKE_SETTINGS_COLD").as_deref() == Ok("1") {
                crate::settings_window::request_open(app.handle(), "general")?;
            } else {
                crate::search_window::request_open(app.handle())?;
            }
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut blocked = false;
                for connection in listener.incoming() {
                    let Ok(mut connection) = connection else {
                        break;
                    };
                    let mut line = String::new();
                    let _ = BufReader::new(&mut connection).read_line(&mut line);
                    if line.trim() == "SEARCH_SIZE" {
                        let response = handle.get_webview_window("search").ok_or_else(|| "search window is not open".to_string())
                            .and_then(|window| {let scale=window.scale_factor().map_err(|error|error.to_string())?;
                                window.inner_size().map(|size|size.to_logical::<f64>(scale)).map_err(|error|error.to_string())});
                        let _ = connection.write_all(format!("{response:?}\n").as_bytes());
                        continue;
                    }
                    if line.trim() == "SETTINGS_MAXIMIZED" {
                        let response = handle.get_webview_window("settings").ok_or_else(|| "settings window is not open".to_string())
                            .and_then(|window| window.is_maximized().map_err(|error| error.to_string()));
                        let _ = connection.write_all(format!("{response:?}\n").as_bytes());
                        continue;
                    }
                    if line.trim() == "APPLICATION_STATUS" {
                        let response=application_fixture_window().map(|hwnd| unsafe {format!("foreground={},iconic={}",windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()==hwnd,windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool())});
                        let _=connection.write_all(format!("{response:?}\n").as_bytes()); continue;
                    }
                    let response = match line.trim() {
                        "OPEN" => crate::search_window::request_open(&handle),
                        "SEARCH_RESIZE" | "SEARCH_MAXIMIZE" | "SEARCH_MINIMIZE" | "SEARCH_RESTORE" => {
                            handle.get_webview_window("search").ok_or_else(|| "search window is not open".to_string())
                                .and_then(|window| match line.trim() {
                                    "SEARCH_RESIZE" => window.set_size(tauri::LogicalSize::new(940.0,660.0)),
                                    "SEARCH_MAXIMIZE" => window.maximize(), "SEARCH_MINIMIZE" => window.minimize(),
                                    _ => window.unmaximize(),
                                }.map_err(|error|error.to_string()))
                        }
                        "SETTINGS" => crate::settings_window::request_open(&handle, "general"),
                        "SETTINGS_SEARCH" => crate::settings_window::request_open(&handle, "search"),
                        "SETTINGS_GESTURES" => crate::settings_window::request_open(&handle, "gestures"),
                        "SETTINGS_FOCUS" => handle.get_webview_window("settings").ok_or("settings is not open".to_string()).and_then(|window|window.set_focus().map_err(|error|error.to_string())),
                        "GESTURE_REAL_SAMPLE" => real_gesture_sample(&handle),
                        "APPLICATION_MINIMIZE" => application_fixture_window().map(|hwnd|unsafe {let _=windows::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd,windows::Win32::UI::WindowsAndMessaging::SW_MINIMIZE);}),
                        "GESTURE_CANCELLED_SAMPLE" => {let state=handle.state::<crate::gestures::GestureState>();state.capture_started();state.capture_cancelled("已取消录制");Ok(())},
                        "GESTURE_SAMPLE" => {
                            let state = handle.state::<crate::gestures::GestureState>();
                            state.capture_started();
                            state.capture_finished(vec![
                                crate::gestures::GesturePoint { x: -200.0, y: 100.0, t: 0 },
                                crate::gestures::GesturePoint { x: -260.0, y: 100.0, t: 100 },
                                crate::gestures::GesturePoint { x: -300.0, y: 150.0, t: 200 },
                                crate::gestures::GesturePoint { x: -260.0, y: 200.0, t: 300 },
                                crate::gestures::GesturePoint { x: -200.0, y: 200.0, t: 400 },
                            ], 400);
                            Ok(())
                        }
                        "GESTURE_DIGIT_SAMPLE" | "GESTURE_UNMATCHED_SAMPLE" | "GESTURE_O_SAMPLE" => {
                            let state = handle.state::<crate::gestures::GestureState>();
                            let points = match line.trim() {
                                "GESTURE_O_SAMPLE" => state.snapshot().standard_templates.into_iter()
                                    .find(|template| template.label == "O").unwrap().points,
                                "GESTURE_DIGIT_SAMPLE" => vec![(0.,200.),(150.,50.),(450.,0.),(800.,100.),(1000.,300.),(900.,450.),(0.,1000.),(1000.,1000.)]
                                    .into_iter().enumerate().map(|(i,(x,y))| crate::gestures::GesturePoint {x,y,t:i as u64 * 100}).collect(),
                                _ => vec![(0.,0.),(1000.,1000.),(0.,1000.),(1000.,0.),(0.,0.),(1000.,500.),(0.,500.),(500.,1000.),(500.,0.)]
                                    .into_iter().enumerate().map(|(i,(x,y))| crate::gestures::GesturePoint {x,y,t:i as u64 * 100}).collect(),
                            };
                            state.capture_started(); state.capture_finished(points,1000);
                            Ok(())
                        }
                        "SETTINGS_EVENT" => {
                            let app = handle.clone();
                            handle.run_on_main_thread(move || {
                                crate::settings_window::request_open(&app, "general").unwrap();
                            }).map_err(|error| error.to_string())
                        }
                        "SETTINGS_CLOSE" => handle.get_webview_window("settings")
                            .ok_or_else(|| "settings window is not open".to_string())
                            .and_then(|window| window.close().map_err(|error| error.to_string())),
                        "SETTINGS_MAXIMIZE" | "SETTINGS_UNMAXIMIZE" => {
                            handle.get_webview_window("settings").ok_or_else(|| "settings window is not open".to_string())
                                .and_then(|window| {
                                    if line.trim() == "SETTINGS_MAXIMIZE" { window.maximize() } else { window.unmaximize() }
                                        .map_err(|error| error.to_string())
                                })
                        }
                        "SEARCH_OFF" | "SEARCH_ON" => {
                            let enabled = line.trim() == "SEARCH_ON";
                            let mut settings = handle.state::<crate::config::ConfigState>().settings.lock().clone();
                            settings.search_enabled = enabled;
                            crate::commands::save_settings(handle.clone(), handle.state(), settings)
                        }
                        "BLOCK" => {
                            let result = unsafe {
                                RegisterHotKey(
                                    None,
                                    0x5100,
                                    MOD_CONTROL | MOD_ALT | MOD_SHIFT,
                                    0x86,
                                )
                            }
                            .map_err(|error| error.to_string());
                            blocked = result.is_ok();
                            result
                        }
                        "TRIGGER" => {
                            // F24 仅由本测试注册；按下/释放配对，不发送文本到其他应用。
                            let keys = [0x11u16, 0x12, 0x10, 0x87];
                            let inputs: Vec<INPUT> = keys
                                .iter()
                                .copied()
                                .map(|key| (key, false))
                                .chain(keys.iter().rev().copied().map(|key| (key, true)))
                                .map(|(key, up)| INPUT {
                                    r#type: INPUT_KEYBOARD,
                                    Anonymous: INPUT_0 {
                                        ki: KEYBDINPUT {
                                            wVk: VIRTUAL_KEY(key),
                                            dwFlags: if up {
                                                KEYEVENTF_KEYUP
                                            } else {
                                                KEYBD_EVENT_FLAGS(0)
                                            },
                                            ..Default::default()
                                        },
                                    },
                                })
                                .collect();
                            let sent =
                                unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
                            if sent == inputs.len() as u32 {
                                Ok(())
                            } else {
                                Err("test hotkey input was not accepted".into())
                            }
                        }
                        "HOTKEY_MESSAGE" => handle.state::<crate::search_window::SearchHotkeyState>()
                            .dispatch_registered_hotkey_for_test(),
                        "ENGINE_OFF" | "ENGINE_ON" => {
                            handle.state::<crate::everything::EverythingState>().set_test_unavailable(line.trim() == "ENGINE_OFF");
                            Ok(())
                        }
                        "QUIT" => {
                            handle.state::<crate::gestures::GestureState>().shutdown();
                            handle.state::<crate::everything::EverythingState>().shutdown();
                            if blocked {
                                unsafe {
                                    let _ = UnregisterHotKey(None, 0x5100);
                                }
                            }
                            control_finished.store(true, Ordering::Release);
                            handle
                                .state::<crate::search_window::SearchHotkeyState>()
                                .shutdown();
                            let _ = connection.write_all(b"OK\n");
                            handle.exit(0);
                            break;
                        }
                        _ => Err("unknown test action".into()),
                    };
                    let _ = connection.write_all(format!("{response:?}\n").as_bytes());
                }
            });
            let handle = app.handle().clone();
            let finished = finished.clone();
            std::thread::spawn(move || {
                let timeout = std::env::var("SAURA_LAUNCHER_SMOKE_TIMEOUT").ok().and_then(|value| value.parse::<u64>().ok()).unwrap_or(120).clamp(15, 180);
                std::thread::sleep(std::time::Duration::from_secs(timeout));
                if !finished.load(Ordering::Acquire) {
                    handle.exit(1);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    app.run(|app, event| match event {
        tauri::RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            app.state::<crate::gestures::GestureState>().shutdown();
            app.state::<crate::everything::EverythingState>().shutdown();
            app.state::<crate::search_window::SearchHotkeyState>().shutdown();
        }
        _ => {}
    });
}
