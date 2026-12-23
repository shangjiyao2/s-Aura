# T7-8: win32 monitor enum + rebuild + dragdrop registration + OleInitialize
import sys

p = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\mod.rs'
s = open(p, encoding='utf-8').read()

def rep(old, new):
    global s
    if old not in s:
        print('MISS:', old[:70].replace('\n', '\\n'))
        sys.exit(1)
    s = s.replace(old, new)

rep('''mod model;
mod render;''', '''mod dragdrop;
mod model;
mod render;''')

rep('''    Arrange,
    /// LL 钩子转发的桌面空白右键画框（phase: 0 start / 1 move / 2 end）
    CreateDrag { label: String, phase: u8, x0: f64, y0: f64, x: f64, y: f64 },
}''', '''    Arrange,
    /// LL 钩子转发的桌面空白右键画框（phase: 0 start / 1 move / 2 end）
    CreateDrag { label: String, phase: u8, x0: f64, y0: f64, x: f64, y: f64 },
    /// 显示器拓扑变化（WM_DISPLAYCHANGE 去抖后）
    Monitors,
}''')

# ---- start(): win32 enumeration, drop tauri monitors ----
rep('''pub fn start(app: AppHandle) -> Result<(), String> {
    let (tx, rx) = channel();
    EVENT_TX.set(tx).map_err(|_| "native already started")?;

    let mut specs = Vec::new();
    let monitors = app.available_monitors().map_err(|e| e.to_string())?;
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().cloned());
    let mut primary_fp = String::new();
    for (i, m) in monitors.iter().enumerate() {
        let name = m.name().cloned().unwrap_or_else(|| format!("monitor-{i}"));
        let size = m.size();
        let pos = m.position();
        let fp = format!("{name}|{}x{}", size.width, size.height);
        if Some(&name) == primary_name.as_ref() || i == 0 {
            primary_fp = fp.clone();
        }
        specs.push(WinSpec {
            label: format!("native-fence-{i}"),
            x: pos.x,
            y: pos.y,
            w: size.width as i32,
            h: size.height as i32,
            scale: m.scale_factor() as f32,
            fingerprint: fp,
        });
    }

    std::thread::Builder::new()
        .name("saura-fence-ui".into())
        .spawn(move || ui_thread(app, specs, primary_fp, rx))
        .map_err(|e| e.to_string())?;
    Ok(())
}''', '''pub fn start(app: AppHandle) -> Result<(), String> {
    let (tx, rx) = channel();
    EVENT_TX.set(tx).map_err(|_| "native already started")?;
    let (specs, primary_fp) = enum_monitor_specs();
    if specs.is_empty() {
        return Err("no monitors".into());
    }
    std::thread::Builder::new()
        .name("saura-fence-ui".into())
        .spawn(move || ui_thread(app, specs, primary_fp, rx))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Win32 显示器枚举（不依赖 tauri 主线程，可在 ui 线程重建时调用）。
fn enum_monitor_specs() -> (Vec<WinSpec>, String) {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
        MONITORINFOF_PRIMARY,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut windows::Win32::Foundation::RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        let list = &mut *(lparam.0 as *mut Vec<isize>);
        list.push(hmon.0 as isize);
        true.into()
    }

    let mut mons: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut mons as *mut Vec<isize> as isize),
        );
    }
    let mut specs = Vec::new();
    let mut primary_fp = String::new();
    for (i, raw) in mons.iter().enumerate() {
        let hmon = HMONITOR(*raw as *mut _);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let ok = unsafe {
            GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _)
        };
        if !ok.as_bool() {
            continue;
        }
        let device_len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let name = String::from_utf16_lossy(&info.szDevice[..device_len]);
        let rc = info.monitorInfo.rcMonitor;
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let mut dx = 96u32;
        let mut dy = 96u32;
        unsafe {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        }
        let scale = dx as f32 / 96.0;
        let fp = format!("{name}|{w}x{h}");
        let is_primary = info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0;
        if is_primary || primary_fp.is_empty() {
            primary_fp = fp.clone();
        }
        specs.push(WinSpec {
            label: format!("native-fence-{i}"),
            x: rc.left,
            y: rc.top,
            w,
            h,
            scale,
            fingerprint: fp,
        });
    }
    (specs, primary_fp)
}''')

# ---- OleInitialize + helper-based window creation in ui_thread ----
rep('''    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("sAuraNativeFence");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(fence_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);

        let renderer = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "native renderer init failed");
                return;
            }
        };

        let snap_grid = settings.snap_grid;
        let mut windows = Vec::new();
        let mut surfaces = HashMap::new();
        for spec in specs {
            let hwnd = match CreateWindowExW(
                windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(
                    REQUIRED_EX as u32 | WS_EX_TRANSPARENT.0,
                ),
                class_name,
                w!("s-Aura"),
                WS_POPUP,
                spec.x,
                spec.y,
                spec.w,
                spec.h,
                None,
                None,
                Some(hinstance.into()),
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    tracing::error!(error = %e, "create native fence window failed");
                    continue;
                }
            };
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            click_through::register_window(
                spec.label.clone(),
                hwnd.0 as isize,
                (spec.x, spec.y),
                (spec.w, spec.h),
                spec.scale as f64,
            );
            match renderer.create_surface(spec.w, spec.h, spec.scale) {
                Ok(s) => {
                    surfaces.insert(hwnd.0 as isize, s);
                }
                Err(e) => tracing::error!(error = %e, "create surface failed"),
            }
            windows.push(WinCtx { hwnd: hwnd.0 as isize, spec });
        }
        if let Some(first) = windows.first() {
            WAKE_HWND.store(first.hwnd, Ordering::SeqCst);
        }''', '''    unsafe {
        // RegisterDragDrop 需要 OLE（含 STA COM）
        let _ = windows::Win32::System::Ole::OleInitialize(None);

        let renderer = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "native renderer init failed");
                return;
            }
        };

        let snap_grid = settings.snap_grid;
        let (windows, surfaces) = create_windows(&renderer, specs);
        if let Some(first) = windows.first() {
            WAKE_HWND.store(first.hwnd, Ordering::SeqCst);
        }''')

# ---- insert create_windows helper before effective_lang ----
rep('''fn effective_lang(setting: &str) -> String {''', '''/// 注册窗口类（一次）并创建全部栅栏窗口 + 表面 + 落靶 + 穿透注册。
unsafe fn create_windows(
    renderer: &Renderer,
    specs: Vec<WinSpec>,
) -> (Vec<WinCtx>, HashMap<isize, Surface>) {
    static REGISTER: std::sync::Once = std::sync::Once::new();
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let class_name = w!("sAuraNativeFence");
    REGISTER.call_once(|| {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(fence_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    let mut windows = Vec::new();
    let mut surfaces = HashMap::new();
    for spec in specs {
        let hwnd = match CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(
                REQUIRED_EX as u32 | WS_EX_TRANSPARENT.0,
            ),
            class_name,
            w!("s-Aura"),
            WS_POPUP,
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                tracing::error!(error = %e, "create native fence window failed");
                continue;
            }
        };
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        click_through::register_window(
            spec.label.clone(),
            hwnd.0 as isize,
            (spec.x, spec.y),
            (spec.w, spec.h),
            spec.scale as f64,
        );
        dragdrop::register(hwnd.0 as isize);
        match renderer.create_surface(spec.w, spec.h, spec.scale) {
            Ok(s) => {
                surfaces.insert(hwnd.0 as isize, s);
            }
            Err(e) => tracing::error!(error = %e, "create surface failed"),
        }
        windows.push(WinCtx { hwnd: hwnd.0 as isize, spec });
    }
    (windows, surfaces)
}

fn effective_lang(setting: &str) -> String {''')

# ---- Monitors event + rebuild ----
rep('''                NativeEvent::CreateDrag { label, phase, x0, y0, x, y } => {''', '''                NativeEvent::Monitors => {
                    self.rebuild();
                    layout_changed = false;
                }
                NativeEvent::CreateDrag { label, phase, x0, y0, x, y } => {''')

rep('''    fn launch(&self, id: &str) {''', '''    /// 显示器拓扑变化：全量重建窗口与模型（T7-8）。
    fn rebuild(&mut self) {
        if let Some(r) = self.rename.take() {
            unsafe {
                let _ = DestroyWindow(HWND(r.edit as *mut _));
            }
        }
        self.interaction = Interaction::None;
        self.toast = None;
        self.do_persist();
        for w in &self.windows {
            dragdrop::revoke(w.hwnd);
            unsafe {
                let _ = DestroyWindow(HWND(w.hwnd as *mut _));
            }
        }
        self.windows.clear();
        self.surfaces.clear();
        click_through::clear_windows();

        let (specs, primary_fp) = enum_monitor_specs();
        let Some(primary_spec) = specs
            .iter()
            .find(|s| s.fingerprint == primary_fp)
            .or_else(|| specs.first())
        else {
            tracing::error!("rebuild: no monitors");
            return;
        };
        let primary_logical = (
            primary_spec.w as f32 / primary_spec.scale,
            primary_spec.h as f32 / primary_spec.scale,
        );
        self.icon_px = (self.icon_logical * primary_spec.scale).round() as u32;

        let layout = {
            let config = self.app.state::<ConfigState>();
            let l = config.layout.lock().clone();
            l
        };
        let online: Vec<String> = specs.iter().map(|s| s.fingerprint.clone()).collect();
        let lang = self.model.lang.clone();
        self.model = Model::init(
            &layout,
            &online,
            &primary_fp,
            primary_logical,
            &self.items,
            &self.rules,
            &lang,
        );

        unsafe {
            let (windows, surfaces) = create_windows(&self.renderer, specs);
            self.windows = windows;
            self.surfaces = surfaces;
            if let Some(first) = self.windows.first() {
                WAKE_HWND.store(first.hwnd, Ordering::SeqCst);
            }
            self.persist(true);
            self.update_regions();
            self.redraw_all();
            for w in &self.windows {
                let _ = ShowWindow(HWND(w.hwnd as *mut _), SW_SHOWNOACTIVATE);
            }
        }
        tracing::info!(windows = self.windows.len(), "native engine rebuilt after display change");
    }

    fn launch(&self, id: &str) {''')

open(p, 'w', encoding='utf-8').write(s)
print('mod.rs monitors/rebuild/dragdrop wired OK')
