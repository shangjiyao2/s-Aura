//! 外部窗口命中检测（T3-7）：判断屏幕某点最上层的可视窗口是否为
//! "外部窗口"（非本进程、非桌面系窗口）。用于自定义拖拽 → OLE 拖出的移交判定。

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
};

struct HitCtx {
    px: i32,
    py: i32,
    my_pid: u32,
    /// 结果：Some(true)=外部窗口，Some(false)=自己/桌面
    result: Option<bool>,
}

/// (px, py) 为物理屏幕坐标。
pub fn foreign_window_at(px: i32, py: i32) -> bool {
    let mut ctx = HitCtx {
        px,
        py,
        my_pid: unsafe { GetCurrentProcessId() },
        result: None,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut ctx as *mut HitCtx as isize),
        );
    }
    ctx.result.unwrap_or(false)
}

/// EnumWindows 自顶向下按 Z 序枚举：第一个包含该点的可视、未 cloak 窗口即命中。
unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
    let ctx = &mut *(lparam.0 as *mut HitCtx);
    if !IsWindowVisible(hwnd).as_bool() {
        return true.into();
    }
    // 跳过 DWM cloaked 窗口（挂起的 UWP 等不可见残留）
    let mut cloaked: u32 = 0;
    let _ = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    );
    if cloaked != 0 {
        return true.into();
    }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return true.into();
    }
    if ctx.px < rect.left || ctx.px >= rect.right || ctx.py < rect.top || ctx.py >= rect.bottom
    {
        return true.into();
    }
    // 命中：判断归属
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == ctx.my_pid {
        ctx.result = Some(false);
        return false.into();
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf);
    let class = if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        String::new()
    };
    let is_desktop = matches!(
        class.as_str(),
        "SysListView32" | "SHELLDLL_DefView" | "WorkerW" | "Progman"
    );
    ctx.result = Some(!is_desktop);
    false.into()
}
