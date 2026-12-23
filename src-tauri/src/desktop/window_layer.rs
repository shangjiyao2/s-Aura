//! 栅栏窗口的桌面层驻留（架构 §3.2 方案 A：钉底窗口）。
//!
//! - 强制 Z 序始终 HWND_BOTTOM（所有应用窗口之下、壁纸层之上）；
//! - 拦截最小化（Win+D / Win+M 不收走栅栏）；
//! - WS_EX_TOOLWINDOW + WS_EX_NOACTIVATE：不进 Alt-Tab、不抢焦点。

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_BOTTOM,
    SC_MINIMIZE, STYLESTRUCT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    WINDOWPOS, WM_STYLECHANGING, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

const SUBCLASS_ID: usize = 0x5A01; // 's-Aura' pin-bottom subclass

/// 栅栏窗口必须恒定持有的扩展样式：
/// LAYERED（TRANSPARENT 要有跨进程穿透语义必须与其组合）、
/// TOOLWINDOW（不进 Alt-Tab/任务栏）。
/// 注意不含 NOACTIVATE：栅栏需要键盘焦点（F2 重命名 / Delete 删除），
/// 点击栅栏获得焦点与点击真实桌面的系统行为一致（T3 决策）。
const REQUIRED_EX: isize = WS_EX_LAYERED.0 as isize | WS_EX_TOOLWINDOW.0 as isize;

/// 对栅栏窗口应用桌面层驻留策略。`raw_hwnd` 为窗口句柄的原始指针值。
/// 初始即进入穿透态；子类化拦截 WM_STYLECHANGING 保证 tao 等任何后续
/// 样式重写都无法抹掉必需标志位（FIX-004 根因：tao 在 show() 时按其
/// 内部缓存整体重写 EXSTYLE）。
pub fn init_fence_window(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut _);
    unsafe {
        // 先装子类（含样式守卫），再设样式，顺序不能反
        let _ = SetWindowSubclass(hwnd, Some(pin_bottom_proc), SUBCLASS_ID, 0);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex | REQUIRED_EX | WS_EX_TRANSPARENT.0 as isize,
        );
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// 切换点击穿透：只增删 WS_EX_TRANSPARENT，并顺带补齐必需标志位。
/// 不可使用 tao 的 set_ignore_cursor_events（它会连 LAYERED 一起移除，
/// 导致透明窗口不再渲染，见 FIX-001）。
pub fn set_pass_through(raw_hwnd: isize, enabled: bool) {
    let hwnd = HWND(raw_hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let mut new_ex = ex | REQUIRED_EX;
        if enabled {
            new_ex |= WS_EX_TRANSPARENT.0 as isize;
        } else {
            new_ex &= !(WS_EX_TRANSPARENT.0 as isize);
        }
        if new_ex != ex {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
        }
    }
}

unsafe extern "system" fn pin_bottom_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_WINDOWPOSCHANGING => {
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            match super::click_through::glue_target(hwnd.0 as isize) {
                -1 => wp.flags |= SWP_NOZORDER,
                -2 => {
                    wp.hwndInsertAfter =
                        windows::Win32::UI::WindowsAndMessaging::HWND_TOP;
                    wp.flags &= !SWP_NOZORDER;
                }
                0 => {
                    wp.hwndInsertAfter = HWND_BOTTOM;
                    wp.flags &= !SWP_NOZORDER;
                }
                raw => {
                    wp.hwndInsertAfter = HWND(raw as *mut _);
                    wp.flags &= !SWP_NOZORDER;
                }
            }
        }
        WM_SYSCOMMAND => {
            if (wparam.0 as u32 & 0xFFF0) == SC_MINIMIZE {
                return LRESULT(0);
            }
        }
        // 样式守卫（FIX-004）：任何 EXSTYLE 写入都强制保留必需标志位，
        // 穿透位按 click_through 的期望状态纠正（tao 重写样式时会一并
        // 抹掉 TRANSPARENT，这里实时修复，钩子无需等待下一次状态变化）。
        WM_STYLECHANGING => {
            if wparam.0 as isize == GWL_EXSTYLE.0 as isize {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                ss.styleNew |= REQUIRED_EX as u32;
                match super::click_through::desired_pass_through(hwnd.0 as isize) {
                    Some(true) => ss.styleNew |= WS_EX_TRANSPARENT.0,
                    Some(false) => ss.styleNew &= !WS_EX_TRANSPARENT.0,
                    None => {}
                }
            }
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}
