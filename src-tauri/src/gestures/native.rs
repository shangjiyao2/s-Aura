//! 独立全局手势线程：仅按住快捷键时采样，原生透明轨迹不抢占前台。

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::AppHandle;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, RegisterClassW, SetTimer,
    SetWindowPos, SetWindowsHookExW, ShowWindow, TranslateMessage, UnhookWindowsHookEx,
    UpdateLayeredWindow, HHOOK, HTTRANSPARENT, HWND_TOPMOST, KBDLLHOOKSTRUCT, MA_NOACTIVATE, MSG,
    PM_NOREMOVE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNOACTIVATE, ULW_ALPHA, WH_KEYBOARD_LL,
    WM_APP, WM_DISPLAYCHANGE, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_MOUSEACTIVATE, WM_NCHITTEST,
    WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::{
    parse_gesture_shortcut as parse_shortcut, GestureConfig, GesturePoint, GestureSnapshot,
    GestureState,
};
use crate::search_window::ParsedHotkey;

const CONTROL_MESSAGE: u32 = WM_APP + 93;
const ESCAPE_RELEASE_MESSAGE: u32 = WM_APP + 94;
const DISPLAY_CHANGE_MESSAGE: u32 = WM_APP + 95;
const FIRST_ID: i32 = 0x6101;
const SECOND_ID: i32 = 0x6102;
const MAX_POINTS: usize = 4096;
const MAX_DURATION_MS: u64 = 10_000;
const MAX_SURFACE_PIXELS: i64 = 16 * 1024 * 1024;
const TILE: i32 = 128;
static ESCAPE_CANCELLED: AtomicBool = AtomicBool::new(false);
static ESCAPE_DOWN: AtomicBool = AtomicBool::new(false);
static ESCAPE_PENDING_HOOK: AtomicIsize = AtomicIsize::new(0);
static WORKER_THREAD_ID: AtomicU32 = AtomicU32::new(0);

enum Request {
    Configure(GestureConfig, mpsc::Sender<Result<GestureSnapshot, String>>),
    Cancel(mpsc::Sender<Result<(), String>>),
}

pub struct Runtime {
    thread_id: u32,
    tx: mpsc::Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl Runtime {
    pub fn start(_app: AppHandle, state: GestureState) -> Result<Self, String> {
        Self::spawn(state)
    }

    fn spawn(state: GestureState) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("s-aura-gesture".into())
            .spawn(move || run(state, rx, ready_tx))
            .map_err(|error| format!("无法启动手势线程：{error}"))?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|error| format!("手势线程未就绪：{error}"))?;
        Ok(Self {
            thread_id,
            tx,
            thread: Some(thread),
        })
    }

    fn wake(&self) -> Result<(), String> {
        unsafe { PostThreadMessageW(self.thread_id, CONTROL_MESSAGE, WPARAM(0), LPARAM(0)) }
            .map_err(|error| format!("无法提交手势操作：{error}"))
    }

    pub fn configure(&self, next: GestureConfig) -> Result<GestureSnapshot, String> {
        let (reply, response) = mpsc::channel();
        self.tx
            .send(Request::Configure(next, reply))
            .map_err(|_| "手势线程已经退出")?;
        self.wake()?;
        response
            .recv()
            .map_err(|_| "手势线程未返回设置结果".to_string())?
    }

    pub fn cancel(&self) -> Result<(), String> {
        let (reply, response) = mpsc::channel();
        self.tx
            .send(Request::Cancel(reply))
            .map_err(|_| "手势线程已经退出")?;
        self.wake()?;
        response
            .recv()
            .map_err(|_| "手势线程未返回取消结果".to_string())?
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if posted.is_ok() {
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

fn run(state: GestureState, rx: mpsc::Receiver<Request>, ready: mpsc::Sender<u32>) {
    let _dpi = match PhysicalDpi::new() {
        Ok(dpi) => dpi,
        Err(error) => {
            state.set_registration(false, Some(error));
            return;
        }
    };
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    let thread_id = unsafe { GetCurrentThreadId() };
    WORKER_THREAD_ID.store(thread_id, Ordering::Relaxed);
    let mut current = state.config();
    let mut parsed = match parse_shortcut(&current.shortcut) {
        Ok(parsed) => parsed,
        Err(error) => {
            state.set_registration(false, Some(error));
            return;
        }
    };
    let mut registered = None;
    if current.enabled {
        match register(FIRST_ID, &parsed) {
            Ok(()) => {
                registered = Some(FIRST_ID);
                state.set_registration(true, None);
            }
            Err(error) => state.set_registration(false, Some(error)),
        }
    } else {
        state.set_registration(false, None);
    }
    if ready.send(thread_id).is_err() {
        if let Some(id) = registered {
            unsafe {
                let _ = UnregisterHotKey(None, id);
            }
        }
        state.set_registration(false, None);
        return;
    }
    let mut capture: Option<Capture> = None;
    let mut exit_error = None;
    loop {
        let received = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if received.0 < 0 {
            exit_error = Some(format!(
                "手势消息线程异常：{}",
                windows::core::Error::from_win32()
            ));
            break;
        }
        if received.0 == 0 {
            break;
        }
        if msg.message == CONTROL_MESSAGE {
            for request in rx.try_iter() {
                match request {
                    Request::Configure(next, reply) => {
                        if capture.take().is_some() {
                            state.capture_cancelled("设置已更改，录制已取消");
                        }
                        let result =
                            configure(&state, &mut current, &mut parsed, &mut registered, next);
                        let _ = reply.send(result);
                    }
                    Request::Cancel(reply) => {
                        capture.take();
                        state.capture_cancelled("已取消录制");
                        let _ = reply.send(Ok(()));
                    }
                }
            }
        } else if msg.message == ESCAPE_RELEASE_MESSAGE {
            release_pending_escape_hook();
        } else if msg.message == DISPLAY_CHANGE_MESSAGE {
            if capture.take().is_some() {
                state.capture_cancelled("显示器配置已改变，录制已取消");
            }
        } else if msg.message == WM_HOTKEY && registered == Some(msg.wParam.0 as i32) {
            if capture.is_none() {
                match Capture::start(&parsed) {
                    Ok(next) => {
                        capture = Some(next);
                        state.capture_started();
                    }
                    Err(error) => state.capture_cancelled(&error),
                }
            }
        } else if msg.message == WM_TIMER {
            if let Some(active) = capture
                .as_mut()
                .filter(|active| active.timer == msg.wParam.0)
            {
                match active.tick(&parsed) {
                    Ok(true) => {
                        let mut finished = capture.take().expect("active capture");
                        let duration = finished.elapsed_ms();
                        let points = std::mem::take(&mut finished.points);
                        drop(finished);
                        state.capture_finished(points, duration);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        capture.take();
                        state.capture_cancelled(&error);
                    }
                }
            }
        } else {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    if capture.take().is_some() {
        state.capture_cancelled("应用退出，录制已取消");
    }
    release_pending_escape_hook();
    ESCAPE_DOWN.store(false, Ordering::Relaxed);
    ESCAPE_CANCELLED.store(false, Ordering::Relaxed);
    WORKER_THREAD_ID.store(0, Ordering::Relaxed);
    if let Some(id) = registered {
        unsafe {
            let _ = UnregisterHotKey(None, id);
        }
    }
    state.set_registration(false, exit_error);
}

struct PhysicalDpi(DPI_AWARENESS_CONTEXT);

impl PhysicalDpi {
    fn new() -> Result<Self, String> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.0.is_null() {
            Err(format!(
                "无法设置手势物理坐标模式：{}",
                windows::core::Error::from_win32()
            ))
        } else {
            Ok(Self(previous))
        }
    }
}

impl Drop for PhysicalDpi {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

fn register(id: i32, key: &ParsedHotkey) -> Result<(), String> {
    unsafe { RegisterHotKey(None, id, key.modifiers | MOD_NOREPEAT, key.key) }
        .map_err(|error| format!("手势快捷键已被占用或无法注册，原设置保留：{error}"))
}

fn configure(
    state: &GestureState,
    current: &mut GestureConfig,
    parsed: &mut ParsedHotkey,
    registered: &mut Option<i32>,
    next: GestureConfig,
) -> Result<GestureSnapshot, String> {
    let next_key = parse_shortcut(&next.shortcut)?;
    if next.enabled && registered.is_some() && *parsed == next_key {
        state.commit_config(&next)?;
    } else if next.enabled {
        let next_id = if *registered == Some(FIRST_ID) {
            SECOND_ID
        } else {
            FIRST_ID
        };
        register(next_id, &next_key)?;
        if let Err(error) = state.commit_config(&next) {
            unsafe {
                let _ = UnregisterHotKey(None, next_id);
            }
            return Err(error);
        }
        if let Some(old_id) = *registered {
            if let Err(error) = unsafe { UnregisterHotKey(None, old_id) } {
                unsafe {
                    let _ = UnregisterHotKey(None, next_id);
                }
                let rollback = state.commit_config(current);
                return Err(format!(
                    "无法释放原手势快捷键：{error}；配置恢复结果：{rollback:?}"
                ));
            }
        }
        *registered = Some(next_id);
    } else {
        let old_id = *registered;
        if let Some(id) = old_id {
            unsafe { UnregisterHotKey(None, id) }
                .map_err(|error| format!("无法释放手势快捷键：{error}"))?;
        }
        if let Err(error) = state.commit_config(&next) {
            if let Some(id) = old_id {
                if let Err(restore) = register(id, parsed) {
                    *registered = None;
                    state.set_registration(false, Some(restore.clone()));
                    return Err(format!("{error}；原快捷键恢复失败：{restore}"));
                }
            }
            return Err(error);
        }
        *registered = None;
    }
    *current = state.config();
    *parsed = next_key;
    state.set_registration(registered.is_some(), None);
    Ok(state.snapshot())
}

fn down(key: u32) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

fn held(key: &ParsedHotkey) -> bool {
    down(key.key)
        && (key.modifiers.0 & MOD_CONTROL.0 == 0 || down(VK_CONTROL.0 as u32))
        && (key.modifiers.0 & MOD_ALT.0 == 0 || down(VK_MENU.0 as u32))
        && (key.modifiers.0 & MOD_SHIFT.0 == 0 || down(VK_SHIFT.0 as u32))
}

unsafe extern "system" fn escape_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let event = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    if event.vkCode == VK_ESCAPE.0 as u32 {
        if matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
            ESCAPE_DOWN.store(true, Ordering::Relaxed);
            ESCAPE_CANCELLED.store(true, Ordering::Relaxed);
        } else if matches!(wparam.0 as u32, WM_KEYUP | WM_SYSKEYUP) {
            ESCAPE_DOWN.store(false, Ordering::Relaxed);
            let thread_id = WORKER_THREAD_ID.load(Ordering::Relaxed);
            if thread_id != 0 {
                let _ = PostThreadMessageW(thread_id, ESCAPE_RELEASE_MESSAGE, WPARAM(0), LPARAM(0));
            }
        }
        return LRESULT(1);
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn release_pending_escape_hook() {
    let hook = ESCAPE_PENDING_HOOK.swap(0, Ordering::Relaxed);
    if hook != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(hook as *mut _));
        }
    }
}

struct Capture {
    started: Instant,
    points: Vec<GesturePoint>,
    overlay: Overlay,
    timer: usize,
    escape_hook: HHOOK,
}

impl Capture {
    fn start(key: &ParsedHotkey) -> Result<Self, String> {
        if !held(key) {
            return Err("请按住手势快捷键并移动鼠标".into());
        }
        if down(VK_ESCAPE.0 as u32) || ESCAPE_DOWN.load(Ordering::Relaxed) {
            return Err("已取消录制".into());
        }
        let mut cursor = POINT::default();
        unsafe { GetCursorPos(&mut cursor) }
            .map_err(|error| format!("无法读取鼠标位置：{error}"))?;
        let mut overlay = Overlay::new()?;
        overlay.segment(cursor, cursor)?;
        ESCAPE_CANCELLED.store(false, Ordering::Relaxed);
        let escape_hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(escape_hook), None, 0) }
            .map_err(|error| format!("无法监听录制取消按键：{error}"))?;
        let timer = unsafe { SetTimer(None, 0, 10, None) };
        if timer == 0 {
            unsafe {
                let _ = UnhookWindowsHookEx(escape_hook);
            }
            return Err("无法启动轨迹采样计时器".into());
        }
        Ok(Self {
            started: Instant::now(),
            points: vec![GesturePoint {
                x: cursor.x as f64,
                y: cursor.y as f64,
                t: 0,
            }],
            overlay,
            timer,
            escape_hook,
        })
    }

    fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// true 表示快捷键已松开；最后位置在松键时也会采样。
    fn tick(&mut self, key: &ParsedHotkey) -> Result<bool, String> {
        if ESCAPE_CANCELLED.load(Ordering::Relaxed) || down(VK_ESCAPE.0 as u32) {
            return Err("已取消录制".into());
        }
        let elapsed = self.elapsed_ms();
        if elapsed > MAX_DURATION_MS {
            return Err("录制超过 10 秒，已取消，请重新绘制".into());
        }
        let released = !held(key);
        let mut cursor = POINT::default();
        unsafe { GetCursorPos(&mut cursor) }
            .map_err(|error| format!("无法读取鼠标位置，录制已取消：{error}"))?;
        let previous = self.points.last().expect("capture starts with a point");
        let distance = (cursor.x as f64 - previous.x).hypot(cursor.y as f64 - previous.y);
        if distance >= 2.0 || (released && distance > 0.0) {
            if self.points.len() >= MAX_POINTS {
                return Err("轨迹点过多，已取消，请缩短绘制".into());
            }
            self.overlay.segment(
                POINT {
                    x: previous.x as i32,
                    y: previous.y as i32,
                },
                cursor,
            )?;
            self.points.push(GesturePoint {
                x: cursor.x as f64,
                y: cursor.y as f64,
                t: elapsed,
            });
        }
        Ok(released)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(None, self.timer);
        }
        if ESCAPE_DOWN.load(Ordering::Relaxed) {
            // 取消后仍吞掉本次 Esc 抬起，避免前台应用只收到半次按键。
            ESCAPE_PENDING_HOOK.store(self.escape_hook.0 as isize, Ordering::Relaxed);
        } else {
            unsafe {
                let _ = UnhookWindowsHookEx(self.escape_hook);
            }
        }
    }
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE => {
            let thread_id = WORKER_THREAD_ID.load(Ordering::Relaxed);
            if thread_id != 0 {
                let _ = PostThreadMessageW(thread_id, DISPLAY_CHANGE_MESSAGE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Bounds {
    fn around(point: POINT) -> Self {
        let x = (point.x - 8).div_euclid(TILE) * TILE;
        let y = (point.y - 8).div_euclid(TILE) * TILE;
        Self {
            x,
            y,
            width: ((point.x + 8 - x) / TILE + 1) * TILE,
            height: ((point.y + 8 - y) / TILE + 1) * TILE,
        }
    }

    fn include(self, point: POINT) -> Self {
        let other = Self::around(point);
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }

    fn pixels(self) -> Result<usize, String> {
        let pixels = self.width as i64 * self.height as i64;
        if self.width <= 0 || self.height <= 0 || pixels > MAX_SURFACE_PIXELS {
            Err("轨迹范围过大，已取消，请在较小范围内绘制".into())
        } else {
            Ok(pixels as usize)
        }
    }
}

struct Overlay {
    hwnd: HWND,
    surface: Option<Surface>,
}

impl Overlay {
    fn new() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|error| error.to_string())?;
            let class = w!("sAuraGestureTrail");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(overlay_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            // 同一进程反复录制时类已经注册，CreateWindowExW 仍使用原类。
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                class,
                w!("s-Aura gesture trail"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|error| format!("无法创建手势轨迹窗口：{error}"))?;
            Ok(Self {
                hwnd,
                surface: None,
            })
        }
    }

    fn segment(&mut self, from: POINT, to: POINT) -> Result<(), String> {
        let bounds = self
            .surface
            .as_ref()
            .map(|surface| surface.bounds)
            .unwrap_or_else(|| Bounds::around(from))
            .include(to);
        bounds.pixels()?;
        if self
            .surface
            .as_ref()
            .is_none_or(|surface| surface.bounds != bounds)
        {
            let mut next = Surface::new(bounds)?;
            if let Some(previous) = self.surface.as_ref() {
                next.copy_from(previous);
            }
            self.surface = Some(next);
        }
        let surface = self.surface.as_mut().expect("allocated trail surface");
        surface.draw_segment(from, to);
        unsafe {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let position = POINT {
                x: bounds.x,
                y: bounds.y,
            };
            let size = SIZE {
                cx: bounds.width,
                cy: bounds.height,
            };
            let origin = POINT::default();
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&position),
                Some(&size),
                Some(surface.dc),
                Some(&origin),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|error| format!("无法显示手势轨迹：{error}"))?;
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                bounds.x,
                bounds.y,
                bounds.width,
                bounds.height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .map_err(|error| format!("无法定位手势轨迹：{error}"))?;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Surface {
    bounds: Bounds,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
}

impl Surface {
    fn new(bounds: Bounds) -> Result<Self, String> {
        let pixels = bounds.pixels()?;
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err("无法读取屏幕绘图设备".into());
            }
            let dc = CreateCompatibleDC(Some(screen));
            ReleaseDC(None, screen);
            if dc.is_invalid() {
                return Err("无法创建轨迹绘图设备".into());
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: bounds.width,
                    biHeight: -bounds.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(format!("无法创建轨迹位图：{error}"));
                }
            };
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(dc);
                return Err("轨迹位图没有像素缓冲区".into());
            }
            let old = SelectObject(dc, HGDIOBJ(bitmap.0));
            if old.is_invalid() || old.0 as isize == -1 {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(dc);
                return Err("无法选取轨迹位图".into());
            }
            std::ptr::write_bytes(bits.cast::<u32>(), 0, pixels);
            Ok(Self {
                bounds,
                dc,
                bitmap,
                old,
                bits: bits.cast(),
            })
        }
    }

    fn copy_from(&mut self, previous: &Self) {
        let dx = (previous.bounds.x - self.bounds.x) as usize;
        let dy = (previous.bounds.y - self.bounds.y) as usize;
        for y in 0..previous.bounds.height as usize {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    previous.bits.add(y * previous.bounds.width as usize),
                    self.bits.add((y + dy) * self.bounds.width as usize + dx),
                    previous.bounds.width as usize,
                );
            }
        }
    }

    fn draw_segment(&mut self, from: POINT, to: POINT) {
        let pixels = unsafe {
            std::slice::from_raw_parts_mut(
                self.bits,
                (self.bounds.width as usize) * (self.bounds.height as usize),
            )
        };
        raster_segment(pixels, self.bounds, from, to);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}

fn raster_segment(pixels: &mut [u32], bounds: Bounds, from: POINT, to: POINT) {
    let dx = (to.x - from.x) as f64;
    let dy = (to.y - from.y) as f64;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as usize;
    // 外圈保证轨迹在明亮窗口上可见，内圈与透明边缘均为预乘 BGRA。
    for (radius, color) in [(3.5, (22u32, 48u32, 75u32)), (2.0, (70u32, 168u32, 255u32))] {
        for step in 0..=steps {
            let t = step as f64 / steps as f64;
            let x = from.x as f64 + dx * t - bounds.x as f64;
            let y = from.y as f64 + dy * t - bounds.y as f64;
            let left = (x - radius - 1.0).floor().max(0.0) as usize;
            let top = (y - radius - 1.0).floor().max(0.0) as usize;
            let right = (x + radius + 1.0).ceil().min(bounds.width as f64 - 1.0) as usize;
            let bottom = (y + radius + 1.0).ceil().min(bounds.height as f64 - 1.0) as usize;
            for py in top..=bottom {
                for px in left..=right {
                    let alpha = ((radius + 0.5 - (px as f64 - x).hypot(py as f64 - y))
                        .clamp(0.0, 1.0)
                        * 255.0) as u32;
                    if alpha == 0 {
                        continue;
                    }
                    let target = &mut pixels[py * bounds.width as usize + px];
                    if alpha >= (*target >> 24) {
                        *target = (alpha << 24)
                            | ((color.0 * alpha / 255) << 16)
                            | ((color.1 * alpha / 255) << 8)
                            | (color.2 * alpha / 255);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppDirs;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetSystemMetrics, GetWindowRect, SetCursorPos, SetForegroundWindow,
        WindowFromPoint, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL, WS_OVERLAPPEDWINDOW,
    };

    fn keys(events: &[(u16, bool)]) -> bool {
        let inputs: Vec<INPUT> = events
            .iter()
            .map(|(key, up)| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(*key),
                        dwFlags: if *up {
                            KEYEVENTF_KEYUP
                        } else {
                            KEYBD_EVENT_FLAGS(0)
                        },
                        ..Default::default()
                    },
                },
            })
            .collect();
        unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
    }

    struct InputGuard {
        cursor: POINT,
        foreground: HWND,
        fixture: HWND,
    }

    impl Drop for InputGuard {
        fn drop(&mut self) {
            let _ = keys(&[
                (0x87, true),
                (0x10, true),
                (0x12, true),
                (0x11, true),
                (0x1b, true),
            ]);
            unsafe {
                let _ = SetCursorPos(self.cursor.x, self.cursor.y);
                let _ = DestroyWindow(self.fixture);
                if !self.foreground.is_invalid() {
                    let _ = SetForegroundWindow(self.foreground);
                }
            }
        }
    }

    unsafe extern "system" fn fixture_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, message, wparam, lparam)
    }

    fn wait_for(state: &GestureState, ready: impl Fn(&GestureSnapshot) -> bool) -> GestureSnapshot {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            pump_fixture_messages();
            let snapshot = state.snapshot();
            if ready(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "native input did not produce expected state: {snapshot:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn pump_fixture_messages() {
        let mut message = MSG::default();
        unsafe {
            while PeekMessageW(
                &mut message,
                None,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
            )
            .as_bool()
            {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    #[test]
    #[ignore = "moves the real cursor and sends paired keys to an isolated native fixture; run explicitly on the local interactive desktop"]
    fn isolated_real_input_captures_release_and_cancels_escape() {
        let _dpi = PhysicalDpi::new().unwrap();
        assert!(
            [0x11, 0x12, 0x10, 0x87, 0x1b].iter().all(|key| !down(*key)),
            "release modifier keys before running the fixture"
        );
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".smoke-test")
            .join(format!("gesture-input-{}", uuid::Uuid::new_v4()));
        let dirs = AppDirs {
            config: root.join("config"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        };
        std::fs::create_dir_all(&dirs.config).unwrap();
        let state = GestureState::load(&dirs);
        let runtime = Runtime::spawn(state.clone()).unwrap();
        runtime
            .configure(GestureConfig {
                enabled: true,
                shortcut: "Ctrl+Alt+Shift+F24".into(),
                templates: Vec::new(),
                ..Default::default()
            })
            .unwrap();
        let mut cursor = POINT::default();
        unsafe {
            GetCursorPos(&mut cursor).unwrap();
        }
        let foreground = unsafe { GetForegroundWindow() };
        let fixture = unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let class = w!("sAuraGestureInputFixture");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(fixture_proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                w!("s-Aura gesture input fixture"),
                WS_OVERLAPPEDWINDOW,
                80,
                80,
                320,
                180,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .unwrap()
        };
        let guard = InputGuard {
            cursor,
            foreground,
            fixture,
        };
        unsafe {
            let _ = ShowWindow(fixture, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(fixture);
        }
        if unsafe { GetForegroundWindow() } != fixture {
            // 用已确认属于测试窗口的客户区点击取得前台，不向未知窗口发送输入。
            unsafe {
                SetWindowPos(
                    fixture,
                    Some(HWND_TOPMOST),
                    80,
                    80,
                    320,
                    180,
                    SWP_SHOWWINDOW,
                )
                .unwrap();
                let mut rect = windows::Win32::Foundation::RECT::default();
                GetWindowRect(fixture, &mut rect).unwrap();
                let point = POINT {
                    x: rect.left + 40,
                    y: rect.top + 70,
                };
                SetCursorPos(point.x, point.y).unwrap();
                pump_fixture_messages();
                let hit = WindowFromPoint(point);
                assert_eq!(
                    windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                        hit,
                        windows::Win32::UI::WindowsAndMessaging::GA_ROOT
                    ),
                    fixture,
                    "only click inside the verified fixture"
                );
                let inputs: Vec<INPUT> = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP]
                    .iter()
                    .map(|flags| INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dwFlags: *flags,
                                ..Default::default()
                            },
                        },
                    })
                    .collect();
                assert_eq!(
                    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32),
                    inputs.len() as u32
                );
                pump_fixture_messages();
                let _ = SetForegroundWindow(fixture);
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while unsafe { GetForegroundWindow() } != fixture && Instant::now() < deadline {
                let mut message = MSG::default();
                unsafe {
                    while PeekMessageW(
                        &mut message,
                        None,
                        0,
                        0,
                        windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
                    )
                    .as_bool()
                    {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert_eq!(
            unsafe { GetForegroundWindow() },
            fixture,
            "fixture must own foreground before global input injection"
        );
        let center = unsafe {
            POINT {
                x: GetSystemMetrics(SM_CXSCREEN) / 2,
                y: GetSystemMetrics(SM_CYSCREEN) / 2,
            }
        };
        unsafe {
            SetCursorPos(center.x + 70, center.y - 50).unwrap();
        }
        assert!(keys(&[
            (0x11, false),
            (0x12, false),
            (0x10, false),
            (0x87, false)
        ]));
        wait_for(&state, |snapshot| snapshot.capturing);
        for (dx, dy) in [(70, -50), (20, -50), (-20, 0), (20, 50), (70, 50)] {
            unsafe {
                SetCursorPos(center.x + dx, center.y + dy).unwrap();
            }
            std::thread::sleep(Duration::from_millis(40));
            pump_fixture_messages();
        }
        assert!(keys(&[(0x87, true)]));
        let completed = wait_for(&state, |snapshot| {
            !snapshot.capturing && snapshot.last_capture.is_some()
        });
        assert!(keys(&[(0x10, true), (0x12, true), (0x11, true)]));
        let capture = completed.last_capture.as_ref().unwrap();
        assert!(capture.points.len() >= 4);
        assert!(capture.duration_ms >= 100);
        std::fs::write(
            root.join("letter-capture.json"),
            serde_json::to_string_pretty(capture).unwrap(),
        )
        .unwrap();
        assert_eq!(
            capture.recognition.label.as_deref(),
            Some("C"),
            "real letter trace: {:?}",
            capture.recognition
        );
        assert_eq!(
            unsafe { GetForegroundWindow() },
            fixture,
            "trail must not steal foreground"
        );
        let saved = state.save_template(&capture.id, "C").unwrap();
        assert_eq!(saved.templates.len(), 1);
        assert_eq!(GestureState::load(&dirs).snapshot().templates[0].label, "C");
        // 使用相同真实输入链路验证一个数字，保持已有 C 校准不变。
        unsafe {
            SetCursorPos(center.x, center.y - 30).unwrap();
        }
        assert!(keys(&[
            (0x11, false),
            (0x12, false),
            (0x10, false),
            (0x87, false)
        ]));
        wait_for(&state, |snapshot| snapshot.capturing);
        for (dx, dy) in [
            (0, -30),
            (24, -54),
            (72, -62),
            (128, -46),
            (160, -14),
            (144, 10),
            (0, 98),
            (160, 98),
        ] {
            unsafe {
                SetCursorPos(center.x + dx, center.y + dy).unwrap();
            }
            std::thread::sleep(Duration::from_millis(40));
            pump_fixture_messages();
        }
        assert!(keys(&[(0x87, true)]));
        let digit = wait_for(&state, |snapshot| {
            !snapshot.capturing && snapshot.last_capture.is_some()
        });
        assert!(keys(&[(0x10, true), (0x12, true), (0x11, true)]));
        std::fs::write(
            root.join("digit-capture.json"),
            serde_json::to_string_pretty(&digit.last_capture).unwrap(),
        )
        .unwrap();
        assert_eq!(
            digit
                .last_capture
                .as_ref()
                .unwrap()
                .recognition
                .label
                .as_deref(),
            Some("2"),
            "real digit trace: {:?}",
            digit.last_capture
        );
        assert!(keys(&[
            (0x11, false),
            (0x12, false),
            (0x10, false),
            (0x87, false)
        ]));
        wait_for(&state, |snapshot| snapshot.capturing);
        assert!(keys(&[(0x1b, false)]));
        let cancelled = wait_for(&state, |snapshot| {
            !snapshot.capturing && snapshot.error.as_deref() == Some("已取消录制")
        });
        assert!(keys(&[
            (0x1b, true),
            (0x87, true),
            (0x10, true),
            (0x12, true),
            (0x11, true)
        ]));
        assert!(cancelled.last_capture.is_none());
        assert_eq!(cancelled.templates.len(), 1);
        std::fs::write(root.join("result.json"), serde_json::to_string_pretty(&serde_json::json!({ "completed": completed, "digit": digit, "cancelled": cancelled, "saved": saved })).unwrap()).unwrap();
        drop(guard);
        drop(runtime);
        assert!(!state.snapshot().registered);
    }

    #[test]
    fn real_registration_conflict_preserves_config_and_disable_releases_key() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".smoke-test")
            .join(format!("gesture-native-{}", uuid::Uuid::new_v4()));
        let dirs = AppDirs {
            config: root.join("config"),
            cache: root.join("cache"),
            logs: root.join("logs"),
        };
        std::fs::create_dir_all(&dirs.config).unwrap();
        let state = GestureState::load(&dirs);
        let runtime = Runtime::spawn(state.clone()).unwrap();
        assert!(!state.snapshot().registered);
        let next = GestureConfig {
            enabled: true,
            shortcut: "Ctrl+Alt+Shift+F24".into(),
            templates: Vec::new(),
            ..Default::default()
        };
        let key = parse_shortcut(&next.shortcut).unwrap();
        let reservation_id = 0x6f01;
        register(reservation_id, &key).expect("F24 fixture shortcut must be free");
        struct Reservation(i32);
        impl Drop for Reservation {
            fn drop(&mut self) {
                unsafe {
                    let _ = UnregisterHotKey(None, self.0);
                }
            }
        }
        let reservation = Reservation(reservation_id);
        assert!(runtime.configure(next.clone()).is_err());
        assert!(!state.config().enabled);
        assert_eq!(state.config().shortcut, GestureConfig::default().shortcut);
        drop(reservation);
        assert!(runtime.configure(next.clone()).unwrap().registered);
        assert!(state.config().enabled);
        let disabled = GestureConfig {
            enabled: false,
            ..next
        };
        assert!(!runtime.configure(disabled).unwrap().registered);
        register(reservation_id, &key).expect("disabling must release the shortcut");
        let reservation = Reservation(reservation_id);
        drop(runtime);
        drop(reservation);
        assert!(!state.snapshot().registered);
        let reloaded = GestureState::load(&dirs);
        assert!(!reloaded.config().enabled);
        assert_eq!(reloaded.config().shortcut, "Ctrl+Alt+Shift+F24");
    }

    #[test]
    fn trail_bounds_expand_across_negative_monitor_coordinates() {
        let first = Bounds::around(POINT { x: -130, y: -20 });
        let expanded = first.include(POINT { x: 200, y: 100 });
        assert!(expanded.x < -130 && expanded.y < -20);
        assert!(expanded.x + expanded.width > 200 && expanded.y + expanded.height > 100);
        assert!(expanded.pixels().is_ok());
        assert!(Bounds {
            x: 0,
            y: 0,
            width: 100_000,
            height: 100_000
        }
        .pixels()
        .is_err());
    }

    #[test]
    fn trail_raster_has_visible_line_and_transparent_background() {
        let bounds = Bounds {
            x: -30,
            y: -30,
            width: 80,
            height: 80,
        };
        let mut pixels = vec![0; bounds.pixels().unwrap()];
        raster_segment(
            &mut pixels,
            bounds,
            POINT { x: -20, y: -20 },
            POINT { x: 30, y: 30 },
        );
        assert_ne!(pixels[10 * 80 + 10], 0);
        assert_ne!(pixels[60 * 80 + 60], 0);
        assert_eq!(pixels[70 * 80 + 5], 0);
        for pixel in pixels {
            let a = pixel >> 24;
            assert!(((pixel >> 16) & 255) <= a && ((pixel >> 8) & 255) <= a && (pixel & 255) <= a);
        }
    }
}
