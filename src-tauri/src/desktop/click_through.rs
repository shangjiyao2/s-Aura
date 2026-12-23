//! 点击穿透调度（架构 §3.3）+ Explorer 重启监听。
//!
//! 专用线程：安装 WH_MOUSE_LL 低级鼠标钩子 + 创建隐藏消息窗口接收
//! TaskbarCreated 广播。钩子回调只做矩形比较；状态变化时通过
//! `set_ignore_cursor_events` 切换窗口可交互性（tao 内部处理
//! WS_EX_TRANSPARENT|WS_EX_LAYERED 的正确组合）。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClassNameW,
    GetAncestor, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, IsWindow,
    RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetWindowsHookExW,
    TranslateMessage, WindowFromPoint, MSLLHOOKSTRUCT, MSG, WH_MOUSE_LL,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW, GA_ROOT,
};

/// 前端上报的交互矩形（CSS 逻辑像素，窗口内坐标）。
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

struct FenceEntry {
    label: String,
    /// 窗口句柄原始值（钩子线程直接切换样式用）
    hwnd: isize,
    /// 窗口左上角（物理屏幕坐标）
    origin: (i32, i32),
    /// 窗口尺寸（物理像素）
    size: (i32, i32),
    scale: f64,
    rects: Vec<Rect>,
    interactive: bool,
    /// 仅用于排除原生图标上的空白手势，不参与窗口穿透调度。
    native_icons: Vec<Rect>,
}

static ENTRIES: OnceLock<Mutex<Vec<FenceEntry>>> = OnceLock::new();
static APP: OnceLock<AppHandle> = OnceLock::new();
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static MENU_DISMISS_GENERATION: AtomicU64 = AtomicU64::new(0);
static LAST_DESKTOP_CLICK: OnceLock<Mutex<Option<(std::time::Instant, i32, i32)>>> = OnceLock::new();
/// v1.2 外部拖拽武装态（架构 §13.4）：左键在外部应用窗口按下、尚未抬起。
/// 武装期间光标进入桌面裸露区时整个层窗口临时可交互，使外部 OLE 拖放
/// （拖文件夹到桌面空白 → 二选一菜单）能命中我们的 IDropTarget。
static EXT_DRAG_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// FIX-024：命中帷幕当前是否已通知原生层铺设（状态变化才通知）。
static VEIL_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// FIX-024：按目标状态通知原生层铺/撤命中帷幕（去重）。
fn set_veil(on: bool) {
    if VEIL_ON.swap(on, std::sync::atomic::Ordering::SeqCst) != on {
        crate::native::notify(crate::native::NativeEvent::ExtDragVeil(on));
    }
}

/// 栅栏窗口 z 序粘附目标（FIX-010）：返回值语义
/// -1 = 已在宿主正上方（保持不动）；-2 = 宿主为最顶（用 HWND_TOP）；
/// 0 = 找不到宿主（回退 HWND_BOTTOM）；其他 = 应插于该窗口之后。
pub fn glue_target(fence: isize) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetWindow, GA_ROOT, GW_HWNDPREV};
    unsafe {
        let Some(dv) = super::icons_layer::find_defview() else { return 0 };
        let host = GetAncestor(dv, GA_ROOT);
        if host.is_invalid() {
            return 0;
        }
        match GetWindow(host, GW_HWNDPREV) {
            Ok(above) if !above.is_invalid() => {
                if above.0 as isize == fence {
                    -1
                } else {
                    above.0 as isize
                }
            }
            _ => -2,
        }
    }
}
/// 桌面空白处右键拖拽画框状态（T3-4，架构 §3.3）。
static RDRAG: OnceLock<Mutex<Option<RightDrag>>> = OnceLock::new();
/// 只观察 Explorer 完成的手势，所有左键消息仍原样传给 Windows。
static DESKTOP_GESTURE: OnceLock<Mutex<Option<DesktopGesture>>> = OnceLock::new();

struct DesktopGesture {
    start: (i32, i32),
    scale: f64,
    moved: bool,
}

fn desktop_gesture() -> &'static Mutex<Option<DesktopGesture>> {
    DESKTOP_GESTURE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn update_native_icon_regions(label: &str, rects: Vec<Rect>) {
    if let Some(entry) = entries().lock().iter_mut().find(|e| e.label == label) {
        entry.native_icons = rects;
    }
}

/// 离开交互区的滞回外扩（CSS px），防止边界抖动（风险清单 #3）。
const HYSTERESIS: f64 = 4.0;
/// 右键拖拽判定阈值（CSS px）：小于该距离视为普通右键。
const RDRAG_THRESHOLD: f64 = 20.0;

struct RightDrag {
    label: String,
    /// 起点（物理屏幕坐标）
    start: (i32, i32),
    win_origin: (i32, i32),
    scale: f64,
    dragging: bool,
    last_emit: (i32, i32),
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CreateDragPayload {
    phase: &'static str, // "start" | "move" | "end"
    x0: f64,
    y0: f64,
    x: f64,
    y: f64,
}

fn rdrag() -> &'static Mutex<Option<RightDrag>> {
    RDRAG.get_or_init(|| Mutex::new(None))
}

fn entries() -> &'static Mutex<Vec<FenceEntry>> {
    ENTRIES.get_or_init(|| Mutex::new(Vec::new()))
}

/// 注册一个栅栏层窗口（fences::create_all 调用）。
pub fn register_window(
    label: String,
    hwnd: isize,
    origin: (i32, i32),
    size: (i32, i32),
    scale: f64,
) {
    entries().lock().push(FenceEntry {
        label,
        hwnd,
        origin,
        size,
        scale,
        rects: Vec::new(),
        interactive: false,
        native_icons: Vec::new(),
    });
}

/// 清空全部窗口注册（显示器热插拔重建前调用）。
pub fn clear_windows() {
    entries().lock().clear();
    *desktop_gesture().lock() = None;
}

pub(crate) fn remove_native_window(hwnd:isize){entries().lock().retain(|entry|entry.hwnd!=hwnd);}

/// 完整新代在页面就绪后一次性注册，保留不属于本次替换的窗口（含 native）。
pub(super) struct WindowRegistration {
    pub label: String,
    pub hwnd: isize,
    pub origin: (i32, i32),
    pub size: (i32, i32),
    pub scale: f64,
    pub rects: Vec<Rect>,
}

fn reconcile_entries(
    es: &mut Vec<FenceEntry>,
    retired: &[String],
    replacements: Vec<WindowRegistration>,
) {
    es.retain(|e| !retired.contains(&e.label) && !replacements.iter().any(|r| r.label == e.label));
    es.extend(replacements.into_iter().map(|r| FenceEntry {
        label: r.label,
        hwnd: r.hwnd,
        origin: r.origin,
        size: r.size,
        scale: r.scale,
        rects: r.rects,
        interactive: false,
        native_icons: Vec::new(),
    }));
}

pub(super) fn replace_windows(retired: &[String], replacements: Vec<WindowRegistration>) {
    reconcile_entries(&mut entries().lock(), retired, replacements);
    let mut drag = rdrag().lock();
    if drag.as_ref().is_some_and(|rd| retired.contains(&rd.label)) {
        *drag = None;
    }
}

/// 前端布局变化时同步交互区域（command: set_interactive_regions）。
pub fn update_regions(label: &str, rects: Vec<Rect>) {
    {
        let mut es = entries().lock();
        if let Some(e) = es.iter_mut().find(|e| e.label == label) {
            e.rects = rects;
            return;
        }
    }
    // 新代窗口仍隐藏，不提前进入 hook 命中集合；首次上报用于重建就绪屏障。
    // 释放 entries 锁后再派发，避免主线程内联切换时反向获取该锁。
    super::fences::regions_ready(label, rects);
}

/// 查询某窗口当前期望的穿透状态（样式守卫 WM_STYLECHANGING 时校正用）。
pub fn desired_pass_through(hwnd: isize) -> Option<bool> {
    entries()
        .lock()
        .iter()
        .find(|e| e.hwnd == hwnd)
        .map(|e| !e.interactive)
}

/// 启动钩子线程（进程生命周期内常驻）。
pub fn start(app: AppHandle) {
    if APP.set(app).is_err() {
        return; // already started
    }
    std::thread::Builder::new()
        .name("saura-desktop-hook".into())
        .spawn(|| unsafe { hook_thread() })
        .expect("spawn hook thread");
}

unsafe fn hook_thread() {
    let hinstance = GetModuleHandleW(None).unwrap_or_default();

    // 隐藏消息窗口：接收 TaskbarCreated（Explorer 重启）广播
    let class_name = w!("sAuraMessageWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(msg_wndproc),
        hInstance: hinstance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    RegisterClassW(&wc);
    let _ = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class_name,
        w!("s-Aura message window"),
        WINDOW_STYLE::default(),
        0,
        0,
        0,
        0,
        None,
        None,
        Some(hinstance.into()),
        None,
    );
    let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));

    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) {
        Ok(_) => tracing::info!("low-level mouse hook installed"),
        Err(e) => tracing::error!(error = %e, "failed to install mouse hook"),
    }

    // "显示桌面"会把桌面窗口组提到顶层，压住钉底的栅栏（FIX-008）。
    // 监听前台切换事件，桌面被提升时把栅栏重新插到桌面正上方。
    {
        use windows::Win32::UI::Accessibility::SetWinEventHook;
        const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
        const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
        let _ = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }

    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe extern "system" fn msg_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if TASKBAR_CREATED.get() == Some(&msg) {
        super::icons_layer::reassert();
        if let Some(app) = APP.get() {
            let _ = app.emit("takeover-recovered", ());
        }
        return LRESULT(0);
    }
    if msg == WM_DISPLAYCHANGE {
        tracing::info!("display change detected");
        schedule_fence_recreate();
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 显示器变化合并重建（T4-4）：延迟 1.2s 在主线程准备新代窗口，
/// 新页面完成初始化后再切换；也用于 WebView2 消息泵重入时推迟下一次准备。
pub(super) fn schedule_fence_recreate() {
    crate::native::mark_display_change();
    use std::sync::atomic::{AtomicBool, Ordering};
    static PENDING: AtomicBool = AtomicBool::new(false);
    if PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(app) = APP.get() else {
        PENDING.store(false, Ordering::SeqCst);
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1200));
        PENDING.store(false, Ordering::SeqCst);
        let app2 = app.clone();
        if crate::native::is_active() {
            crate::native::notify(crate::native::NativeEvent::Monitors);
            let _ = app2.emit("monitors-changed", ());
            return;
        }
        let _ = app.run_on_main_thread(move || {
            match super::fences::refresh_if_changed(&app2) {
                Ok(true) => {
                    let _ = app2.emit("monitors-changed", ());
                }
                Ok(false) => {}
                Err(e) => tracing::error!(error = %e, "recreate fence windows failed"),
            }
        });
    });
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if !crate::tray::desktop_enabled() {
        *desktop_gesture().lock() = None;
        EXT_DRAG_ARMED.store(false, Ordering::SeqCst);
        set_veil(false);
        return CallNextHookEx(None, code, wparam, lparam);
    }
    if code >= 0 {
        let data = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let (px, py) = (data.pt.x, data.pt.y);
        match wparam.0 as u32 {
            WM_MOUSEMOVE => {
                on_mouse_move(px, py);
                on_rdrag_move(px, py);
                observe_desktop_move(px, py);
            }
            WM_LBUTTONDOWN => {
                let generation = MENU_DISMISS_GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
                if queue_desktop_menu_dismiss(px, py, generation) {
                    *desktop_gesture().lock() = None;
                    // 菜单取消点击不参与桌面双击或外部拖拽；原始输入仍交给 Windows。
                    *LAST_DESKTOP_CLICK.get_or_init(|| Mutex::new(None)).lock() = None;
                    EXT_DRAG_ARMED.store(false, Ordering::SeqCst);
                    set_veil(false);
                } else {
                    on_desktop_lbutton(px, py);
                    arm_ext_drag(px, py);
                    observe_desktop_down(px, py);
                }
            }
            WM_LBUTTONUP => {
                EXT_DRAG_ARMED.store(false, std::sync::atomic::Ordering::SeqCst);
                // FIX-024：松手立即撤命中帷幕（不等下一次鼠标移动）
                set_veil(false);
                if desktop_gesture().lock().take().is_some_and(|gesture| gesture.moved) {
                    crate::native::notify(crate::native::NativeEvent::DesktopChanged);
                }
            }
            WM_RBUTTONDOWN => {
                *desktop_gesture().lock() = None;
                MENU_DISMISS_GENERATION.fetch_add(1, Ordering::Relaxed);
                on_rbutton_down(px, py);
            }
            WM_RBUTTONUP => {
                if on_rbutton_up(px, py) {
                    // 拖拽画框结束：吃掉抬起事件，抑制桌面右键菜单
                    return LRESULT(1);
                }
            }
            _ => {}
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

fn desktop_blank(entry: &FenceEntry, px: i32, py: i32) -> bool {
    if px < entry.origin.0 || px >= entry.origin.0 + entry.size.0
        || py < entry.origin.1 || py >= entry.origin.1 + entry.size.1 { return false; }
    let (x, y) = ((px - entry.origin.0) as f64 / entry.scale, (py - entry.origin.1) as f64 / entry.scale);
    !entry.rects.iter().chain(&entry.native_icons)
        .any(|r| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
}

fn observe_desktop_down(px: i32, py: i32) {
    *desktop_gesture().lock() = None;
    if !is_desktop_under_point(px, py) { return; }
    let scale = entries().lock().iter().find(|entry| !entry.interactive
        && px >= entry.origin.0 && px < entry.origin.0 + entry.size.0
        && py >= entry.origin.1 && py < entry.origin.1 + entry.size.1).map(|entry| entry.scale);
    if let Some(scale) = scale {
        *desktop_gesture().lock() = Some(DesktopGesture { start: (px, py), scale, moved: false });
    }
}

fn observe_desktop_move(px: i32, py: i32) {
    let mut guard = desktop_gesture().lock();
    let Some(gesture) = guard.as_mut() else { return };
    if !gesture.moved && ((px - gesture.start.0) as f64).hypot((py - gesture.start.1) as f64) / gesture.scale >= 5.0 {
        gesture.moved = true;
        *LAST_DESKTOP_CLICK.get_or_init(|| Mutex::new(None)).lock() = None;
    }
}

/// 双击桌面空白处 → 全局显隐栅栏（v0.3 P1-1）。
fn on_desktop_lbutton(px: i32, py: i32) {
    use std::time::Instant;
    // 仅当点击落在穿透区且下方是桌面窗口
    let on_desktop = {
        let es = entries().lock();
        es.iter().any(|e| !e.interactive && desktop_blank(e, px, py))
    } && is_desktop_under_point(px, py);
    let last = LAST_DESKTOP_CLICK.get_or_init(|| Mutex::new(None));
    if !on_desktop {
        *last.lock() = None;
        return;
    }
    let now = Instant::now();
    let dbl_ms =
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u128;
    let mut guard = last.lock();
    let is_double = guard
        .map(|(t, lx, ly)| {
            (now - t).as_millis() <= dbl_ms && (px - lx).abs() <= 6 && (py - ly).abs() <= 6
        })
        .unwrap_or(false);
    if is_double {
        *guard = None;
        drop(guard);
        // 钩子回调内禁止重活：派发到独立线程执行显隐
        if let Some(app) = APP.get() {
            let app = app.clone();
            std::thread::spawn(move || crate::tray::toggle_fences_clean(&app));
        }
    } else {
        *guard = Some((now, px, py));
    }
}

fn matches_desktop_menu_click(
    menu_class: &str,
    menu_pid: u32,
    desktop_pid: u32,
    hit_root: isize,
    desktop: isize,
) -> bool {
    menu_class == "XamlExplorerHostIslandWindow_WASDK"
        && menu_pid != 0 && menu_pid == desktop_pid
        && desktop != 0 && hit_root == desktop
}

/// 只识别同 Explorer 进程的新版菜单，以及命中真实桌面根窗口的外部点击。
fn desktop_menu_target(px: i32, py: i32) -> Option<(isize, isize)> {
    unsafe {
        let menu = GetForegroundWindow();
        let class = window_class(menu)?;
        if class != "XamlExplorerHostIslandWindow_WASDK" {
            return None;
        }
        let defview = super::icons_layer::find_defview()?;
        let desktop = GetAncestor(defview, GA_ROOT);
        if !IsWindow(Some(menu)).as_bool() || !IsWindow(Some(desktop)).as_bool() {
            return None;
        }
        let mut menu_pid = 0;
        let mut desktop_pid = 0;
        GetWindowThreadProcessId(menu, Some(&mut menu_pid));
        GetWindowThreadProcessId(desktop, Some(&mut desktop_pid));
        let hit = WindowFromPoint(POINT { x: px, y: py });
        let hit_root = GetAncestor(hit, GA_ROOT);
        matches_desktop_menu_click(
            &class, menu_pid, desktop_pid, hit_root.0 as isize, desktop.0 as isize,
        ).then_some((menu.0 as isize, desktop.0 as isize))
    }
}

fn queue_desktop_menu_dismiss(px: i32, py: i32, generation: u64) -> bool {
    let Some(target) = desktop_menu_target(px, py) else { return false };
    // LL 钩子只排队，跨进程焦点操作不能阻塞鼠标输入管线。
    let spawned = std::thread::Builder::new().name("saura-menu-dismiss".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if MENU_DISMISS_GENERATION.load(Ordering::Relaxed) != generation
            || desktop_menu_target(px, py) != Some(target)
        {
            return;
        }
        unsafe {
            let menu = HWND(target.0 as *mut _);
            let desktop = HWND(target.1 as *mut _);
            if MENU_DISMISS_GENERATION.load(Ordering::Relaxed) == generation
                && GetForegroundWindow() == menu && IsWindow(Some(desktop)).as_bool()
            {
                let activated = SetForegroundWindow(desktop).as_bool();
                tracing::info!(activated, "desktop menu dismissal requested");
            }
        }
    });
    if let Err(error) = spawned {
        tracing::warn!(%error, "queue desktop menu dismissal failed");
        return false;
    }
    true
}

/// 桌面空白处（穿透区且下方是桌面窗口）右键按下 → 记录潜在画框起点。
fn on_rbutton_down(px: i32, py: i32) {
    let mut candidate: Option<RightDrag> = None;
    {
        let es = entries().lock();
        for e in es.iter() {
            let in_window = px >= e.origin.0
                && px < e.origin.0 + e.size.0
                && py >= e.origin.1
                && py < e.origin.1 + e.size.1;
            if !in_window || e.interactive || !desktop_blank(e, px, py) {
                continue;
            }
            if is_desktop_under_point(px, py) {
                candidate = Some(RightDrag {
                    label: e.label.clone(),
                    start: (px, py),
                    win_origin: e.origin,
                    scale: e.scale,
                    dragging: false,
                    last_emit: (px, py),
                });
            }
            break;
        }
    }
    *rdrag().lock() = candidate;
}

fn on_rdrag_move(px: i32, py: i32) {
    let mut guard = rdrag().lock();
    let Some(rd) = guard.as_mut() else { return };
    let dist_css = (((px - rd.start.0).pow(2) + (py - rd.start.1).pow(2)) as f64).sqrt()
        / rd.scale;
    if !rd.dragging {
        if dist_css < RDRAG_THRESHOLD {
            return;
        }
        rd.dragging = true;
        emit_rdrag(rd, "start", px, py);
    }
    // 2px 以上变化才转发，避免事件洪泛
    if (px - rd.last_emit.0).abs() > 2 || (py - rd.last_emit.1).abs() > 2 {
        rd.last_emit = (px, py);
        emit_rdrag(rd, "move", px, py);
    }
}

/// 返回 true 表示应吃掉本次右键抬起。
fn on_rbutton_up(px: i32, py: i32) -> bool {
    let taken = rdrag().lock().take();
    if let Some(rd) = taken {
        if rd.dragging {
            emit_rdrag(&rd, "end", px, py);
            return true;
        }
    }
    false
}

fn emit_rdrag(rd: &RightDrag, phase: &'static str, px: i32, py: i32) {
    let x0 = (rd.start.0 - rd.win_origin.0) as f64 / rd.scale;
    let y0 = (rd.start.1 - rd.win_origin.1) as f64 / rd.scale;
    let x = (px - rd.win_origin.0) as f64 / rd.scale;
    let y = (py - rd.win_origin.1) as f64 / rd.scale;
    // 原生栅栏层
    crate::native::notify(crate::native::NativeEvent::CreateDrag {
        label: rd.label.clone(),
        phase: match phase {
            "start" => 0,
            "move" => 1,
            _ => 2,
        },
        x0,
        y0,
        x,
        y,
    });
    // WebView 栅栏层
    let Some(app) = APP.get() else { return };
    let payload = CreateDragPayload { phase, x0, y0, x, y };
    let _ = app.emit_to(rd.label.as_str(), "fence-create-drag", payload);
}

/// v1.2 查询外部拖拽武装态（dragdrop 空白区落靶判定用）。
pub fn ext_drag_armed() -> bool {
    EXT_DRAG_ARMED.load(std::sync::atomic::Ordering::SeqCst)
}

/// 光标下方（穿透我们的窗口后）是否为桌面系窗口。
fn is_desktop_under_point(px: i32, py: i32) -> bool {
    matches!(
        window_class_at(px, py).as_deref(),
        Some("SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman")
    )
}

/// 光标下方窗口的类名（WindowFromPoint，跳过 EX_TRANSPARENT 窗口）。
fn window_class_at(px: i32, py: i32) -> Option<String> {
    unsafe {
        let hwnd = WindowFromPoint(POINT { x: px, y: py });
        window_class(hwnd)
    }
}

fn window_class(hwnd: HWND) -> Option<String> {
    unsafe {
        if hwnd.is_invalid() {
            return None;
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut buf);
        if n <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// v1.2 左键按下即判定是否武装外部拖拽：按点在外部应用窗口上
/// （非桌面、非自家栅栏层）才武装——普通桌面点击/栅栏内交互不受影响。
fn arm_ext_drag(px: i32, py: i32) {
    let armed = window_class_at(px, py).is_some_and(|class| external_drag_source(&class));
    EXT_DRAG_ARMED.store(armed, std::sync::atomic::Ordering::SeqCst);
}

fn external_drag_source(class: &str) -> bool {
    !matches!(class, "sAuraNativeFence" | "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman")
}

fn on_mouse_move(px: i32, py: i32) {
    // v1.2 外部拖拽武装期：光标处顶层为桌面（或已是自家层窗口）时整窗可交互，
    // 让外部 OLE 拖放能进入 IDropTarget；上方有应用窗口时立即还原穿透
    let ext_boost = EXT_DRAG_ARMED.load(std::sync::atomic::Ordering::SeqCst)
        && matches!(
            window_class_at(px, py).as_deref(),
            Some(
                "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman"
                    | "sAuraNativeFence"
            )
        );
    // FIX-024：ULW 分层窗口的 OLE 命中按像素 alpha 判定，空白区 alpha=0 会被
    // WindowFromPoint 穿透（拖放直接落到 Explorer 桌面）。boost 期间通知原生层
    // 铺一层近乎全透明的命中帷幕，boost 结束即撤（状态变化才通知，避免事件洪泛）
    set_veil(ext_boost);
    let mut toggles: Vec<(isize, bool)> = Vec::new();
    {
        let mut es = entries().lock();
        for e in es.iter_mut() {
            let in_window = px >= e.origin.0
                && px < e.origin.0 + e.size.0
                && py >= e.origin.1
                && py < e.origin.1 + e.size.1;
            let mut inside = false;
            if in_window && !e.rects.is_empty() {
                let lx = (px - e.origin.0) as f64 / e.scale;
                let ly = (py - e.origin.1) as f64 / e.scale;
                let pad = if e.interactive { HYSTERESIS } else { 0.0 };
                inside = e.rects.iter().any(|r| {
                    lx >= r.x - pad
                        && lx <= r.x + r.w + pad
                        && ly >= r.y - pad
                        && ly <= r.y + r.h + pad
                });
            }
            if in_window && ext_boost {
                inside = true;
            }
            if inside != e.interactive {
                e.interactive = inside;
                toggles.push((e.hwnd, inside));
            }
        }
    }
    // 样式切换派发到主线程异步执行（run_on_main_thread 仅投递，不等待）。
    // 严禁在 LL 钩子回调里直接对主线程窗口调 SetWindowLongPtrW：
    // 那是跨线程同步调用，主线程一忙会阻塞全系统鼠标输入管线（FIX-002）。
    if !toggles.is_empty() {
        if let Some(app) = APP.get() {
            let _ = app.run_on_main_thread(move || {
                for (hwnd, _) in toggles {
                    // 重建可能已退役该 HWND；只应用仍登记窗口的最新期望状态。
                    if let Some(pass_through) = desired_pass_through(hwnd) {
                        super::window_layer::set_pass_through(hwnd, pass_through);
                    }
                }
            });
        }
    }
}


// ---------- z 序守卫（FIX-008） ----------

unsafe extern "system" fn foreground_proc(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // 桌面激活会短暂覆盖栅栏；首轮立即校正，180/580ms 兜住显示桌面动画。
    std::thread::spawn(|| {
        fix_fence_zorder();
        std::thread::sleep(std::time::Duration::from_millis(180));
        fix_fence_zorder();
        std::thread::sleep(std::time::Duration::from_millis(400));
        fix_fence_zorder();
    });
}

/// "显示桌面"把宿主提升后，栅栏因粘附策略（glue_target）只需被"碰一下"
/// 就会归位到宿主正上方；仅在确实被宿主覆盖时触碰，平时零动作。
fn fix_fence_zorder() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetWindow, SetWindowPos, GA_ROOT, GW_HWNDPREV, HWND_TOP,
        SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    unsafe {
        let Some(defview) = super::icons_layer::find_defview() else { return };
        let host = GetAncestor(defview, GA_ROOT);
        if host.is_invalid() {
            return;
        }
        let hwnds: Vec<isize> = entries().lock().iter().map(|e| e.hwnd).collect();
        for raw in hwnds {
            let hwnd = HWND(raw as *mut _);
            let mut covered = false;
            let mut cur = GetWindow(hwnd, GW_HWNDPREV).ok();
            while let Some(c) = cur {
                if c.is_invalid() {
                    break;
                }
                if c == host {
                    covered = true;
                    break;
                }
                cur = GetWindow(c, GW_HWNDPREV).ok();
            }
            if !covered {
                continue;
            }
            // 任意一次 SetWindowPos 都会被 WM_WINDOWPOSCHANGING 粘附逻辑归位
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
            tracing::debug!("fence nudged back above desktop host");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_menu_outside_click_matches_only_the_real_desktop() {
        assert!(matches_desktop_menu_click("XamlExplorerHostIslandWindow_WASDK", 10, 10, 100, 100));
        assert!(!matches_desktop_menu_click("XamlExplorerHostIslandWindow_WASDK", 10, 10, 200, 100));
        assert!(!matches_desktop_menu_click("XamlExplorerHostIslandWindow_WASDK", 10, 10, 0, 0));
    }

    #[test]
    fn foreign_apps_classic_menus_and_other_xaml_windows_are_not_dismissed() {
        assert!(!matches_desktop_menu_click("XamlExplorerHostIslandWindow_WASDK", 20, 10, 100, 100));
        assert!(!matches_desktop_menu_click("XamlExplorerHostIslandWindow_WASDK", 0, 0, 100, 100));
        for class in ["#32768", "XamlExplorerHostIslandWindow", "Chrome_WidgetWin_1", "sAuraNativeFence"] {
            assert!(!matches_desktop_menu_click(class, 10, 10, 100, 100));
        }
    }

    fn registration(label: &str, hwnd: isize) -> WindowRegistration {
        WindowRegistration {
            label: label.into(),
            hwnd,
            origin: (-1920, 0),
            size: (1920, 1080),
            scale: 1.5,
            rects: vec![Rect {
                x: 10.0,
                y: 20.0,
                w: 30.0,
                h: 40.0,
            }],
        }
    }

    #[test]
    fn native_icons_exclude_blank_gestures_without_becoming_interactive() {
        let mut es = Vec::new();
        reconcile_entries(&mut es, &[], vec![registration("native-fence-0", 1)]);
        let entry = &mut es[0];
        assert!(desktop_blank(entry, -1800, 100));
        entry.native_icons.push(Rect { x: 80.0, y: 50.0, w: 40.0, h: 60.0 });
        assert!(!desktop_blank(entry, -1770, 100));
        assert!(!entry.interactive);
        assert_eq!(entry.rects.len(), 1);
        assert!(desktop_blank(entry, -1650, 100));
        // 负坐标显示器和 150% DPI：逻辑 (20, 30) 位于已有交互区内。
        assert!(!desktop_blank(entry, -1890, 45));
        assert!(!desktop_blank(entry, -1921, 100));
        assert!(!desktop_blank(entry, 0, 100));
        assert!(!desktop_blank(entry, -1800, 1080));
        // 即使样式切换有滞后，也以实际矩形排除图标/栅栏而非 interactive 缓存。
        entry.interactive = true;
        assert!(desktop_blank(entry, -1650, 100));
    }

    #[test]
    fn explorer_desktop_gestures_never_arm_the_external_drop_veil() {
        for class in ["SysListView32", "SHELLDLL_DefView", "WorkerW", "Progman", "sAuraNativeFence"] {
            assert!(!external_drag_source(class));
        }
        assert!(external_drag_source("CabinetWClass"));
        assert!(external_drag_source("Chrome_WidgetWin_1"));
    }

    #[test]
    fn generation_switch_preserves_unrelated_windows_and_ready_regions() {
        let mut es = Vec::new();
        reconcile_entries(
            &mut es,
            &[],
            vec![
                registration("native-fence-0", 1),
                registration("fence-g1-0", 2),
            ],
        );
        es[0].interactive = true;
        reconcile_entries(
            &mut es,
            &["fence-g1-0".into()],
            vec![registration("fence-g2-0", 3), registration("fence-g2-1", 4)],
        );
        assert_eq!(es.len(), 3);
        assert_eq!(es[0].label, "native-fence-0");
        assert!(es[0].interactive);
        assert!(!es.iter().any(|e| e.hwnd == 2));
        let new = es.iter().find(|e| e.hwnd == 3).unwrap();
        assert_eq!(new.origin, (-1920, 0));
        assert_eq!(new.scale, 1.5);
        assert_eq!(new.rects[0].x, 10.0);
        assert!(!new.interactive);
    }

    #[test]
    fn cleanup_of_failed_generation_does_not_remove_active_entries() {
        let mut es = Vec::new();
        reconcile_entries(&mut es, &[], vec![registration("fence-g1-0", 1)]);
        es[0].interactive = true;
        reconcile_entries(&mut es, &["fence-g2-0".into()], Vec::new());
        assert_eq!(es.len(), 1);
        assert!(es[0].interactive);
        assert_eq!(es[0].hwnd, 1);
    }

    #[test]
    fn replacing_registered_label_does_not_leave_duplicate_handles() {
        let mut es = Vec::new();
        reconcile_entries(&mut es, &[], vec![registration("fence-g1-0", 1)]);
        reconcile_entries(&mut es, &[], vec![registration("fence-g1-0", 2)]);
        assert_eq!(es.len(), 1);
        assert_eq!(es[0].hwnd, 2);
    }
}
