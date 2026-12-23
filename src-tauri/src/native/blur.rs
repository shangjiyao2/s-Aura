//! 真毛玻璃背板（v0.3 P1-3）：每个栅栏一个 DWM Acrylic 背板窗口，
//! 垫在栅栏 ULW 渲染层正下方，跟随栅栏矩形移动缩放。
//! ULW 分层窗口自身无法做背景模糊，故用独立背板承载系统级 Acrylic。

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos,
    ShowWindow, SWP_NOACTIVATE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: i32 = 2;

#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    gradient: u32,
    animation_id: i32,
}

#[repr(C)]
struct CompositionAttribData {
    attrib: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

type SwcaFn = unsafe extern "system" fn(HWND, *mut CompositionAttribData) -> i32;

unsafe extern "system" fn blur_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn swca() -> Option<SwcaFn> {
    unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        let f = GetProcAddress(user32, windows::core::s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<_, SwcaFn>(f))
    }
}

/// 应用/更新亚克力效果：opacity 驱动着色浓度（低=清透，高=浓重）。
pub fn apply_acrylic(blur: isize, dark: bool, opacity: f32) {
    let Some(f) = swca() else { return };
    let a = (opacity.clamp(0.05, 0.92) * 255.0) as u32;
    let (r, g, b) = if dark { (16u32, 16u32, 20u32) } else { (250u32, 250u32, 252u32) };
    let gradient = (a << 24) | (b << 16) | (g << 8) | r; // ABGR
    let hwnd = HWND(blur as *mut _);
    unsafe {
        let mut policy = AccentPolicy {
            state: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
            flags: 0,
            gradient,
            animation_id: 0,
        };
        let mut data = CompositionAttribData {
            attrib: 19,
            data: &mut policy as *mut _ as *mut _,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        if f(hwnd, &mut data) == 0 {
            policy.state = 3; // 旧版 Win10 回退普通模糊
            let mut data2 = CompositionAttribData {
                attrib: 19,
                data: &mut policy as *mut _ as *mut _,
                size: std::mem::size_of::<AccentPolicy>(),
            };
            let _ = f(hwnd, &mut data2);
        }
    }
}

/// 创建一个亚克力背板窗口（初始隐藏，需 set_pos 后显示）。
pub fn create(owner_fence: isize, dark: bool, opacity: f32) -> Option<isize> {
    unsafe {
        static REGISTER: std::sync::Once = std::sync::Once::new();
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("sAuraBlurHost");
        REGISTER.call_once(|| {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(blur_wndproc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&wc);
        });
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(
                WS_EX_LAYERED.0
                    | WS_EX_TRANSPARENT.0
                    | WS_EX_TOOLWINDOW.0
                    | WS_EX_NOACTIVATE.0,
            ),
            class_name,
            w!("s-Aura blur"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            Some(HWND(owner_fence as *mut _)),
            None,
            Some(hinstance.into()),
            None,
        )
        .ok()?;

        apply_acrylic(hwnd.0 as isize, dark, opacity);
        // Win11 圆角（Win10 忽略错误，保持直角）
        let pref: i32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(
                DWMWA_WINDOW_CORNER_PREFERENCE as i32,
            ),
            &pref as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        Some(hwnd.0 as isize)
    }
}

/// 定位背板到栅栏物理矩形，并压在栅栏渲染窗口正下方。
pub fn set_pos(blur: isize, fence: isize, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let hwnd = HWND(blur as *mut _);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND(fence as *mut _)), // insertAfter=栅栏窗口 → 位于其正下方
            x,
            y,
            w.max(1),
            h.max(1),
            SWP_NOACTIVATE,
        );
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

pub fn set_visible(blur: isize, visible: bool) {
    unsafe {
        let _ = ShowWindow(
            HWND(blur as *mut _),
            if visible {
                SW_SHOWNOACTIVATE
            } else {
                windows::Win32::UI::WindowsAndMessaging::SW_HIDE
            },
        );
    }
}

pub fn destroy(blur: isize) {
    unsafe {
        let _ = DestroyWindow(HWND(blur as *mut _));
    }
}
