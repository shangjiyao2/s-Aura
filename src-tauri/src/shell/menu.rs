//! 系统原生右键菜单（架构 §3.5，需求 P0-5）：IContextMenu。
//!
//! 菜单 owner 是本 STA 线程上的隐藏窗口（栅栏窗口是 NOACTIVATE 的，
//! 不适合做菜单 owner）。同父项沿用父目录菜单，跨父项由绝对 ShellItem 数组聚合。

use windows::core::{w, Interface, PCSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{
    IContextMenu, IContextMenu2, IContextMenu3, CMF_NORMAL, CMINVOKECOMMANDINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetForegroundWindow,
    GetWindowThreadProcessId, IsWindow, PostMessageW,
    RegisterClassW, SetForegroundWindow, TrackPopupMenuEx, HMENU, SW_SHOWNORMAL,
    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WNDCLASSW,
};

use super::selection::{show_selection_error, ShellSelection};

fn cancellation_focus_target(
    cancelled: bool,
    current: HWND,
    owner: HWND,
    previous: HWND,
    previous_valid: bool,
    previous_is_ours: bool,
) -> Option<HWND> {
    (cancelled && previous_valid && previous_is_ours && previous != owner
        && (current.is_invalid() || current == owner)).then_some(previous)
}

/// 取消菜单后只归还本应用原窗口的焦点；其他应用已获得焦点时保持不动。
unsafe fn restore_cancelled_menu_focus(owner: HWND, previous: HWND) {
    let mut pid = 0;
    GetWindowThreadProcessId(previous, Some(&mut pid));
    if let Some(target) = cancellation_focus_target(
        true, GetForegroundWindow(), owner, previous,
        IsWindow(Some(previous)).as_bool(), pid == GetCurrentProcessId(),
    ) {
        // 前台可能正在切换，调用前再次确认没有其他窗口接管。
        let current = GetForegroundWindow();
        if current.is_invalid() || current == owner {
            let _ = SetForegroundWindow(target);
        }
    }
}

/// FIX-025：TrackPopupMenu 模态期间的活动菜单对象（本 STA 线程独占）。
/// NanaZip/7-Zip/"发送到"/"打开方式"等级联子菜单由 shell 扩展在
/// WM_INITMENUPOPUP 时延迟填充，必须把菜单消息转发给 IContextMenu2/3，
/// 否则二级菜单为空白。
enum MenuFilter {
    M3(IContextMenu3),
    M2(IContextMenu2),
}

thread_local! {
    static MENU_FILTER: std::cell::RefCell<Option<MenuFilter>> =
        const { std::cell::RefCell::new(None) };
}

/// 在 shell 线程上创建隐藏 owner 窗口（菜单宿主）。
pub fn create_owner_window() -> isize {
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("sAuraShellOwner");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(owner_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("s-Aura shell owner"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
        .map(|h| h.0 as isize)
        .unwrap_or(0)
    }
}

unsafe extern "system" fn owner_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    // FIX-025：级联子菜单消息转发（仅菜单模态期间 MENU_FILTER 有值）
    if matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        let handled = MENU_FILTER.with(|cell| {
            let borrow = cell.borrow();
            match borrow.as_ref()? {
                MenuFilter::M3(icm3) => {
                    let mut result = LRESULT(0);
                    icm3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut result)).ok()?;
                    Some(result)
                }
                MenuFilter::M2(icm2) => {
                    // IContextMenu2 不处理 WM_MENUCHAR（需 HandleMenuMsg2 返回值）
                    if msg == WM_MENUCHAR {
                        return None;
                    }
                    icm2.HandleMenuMsg(msg, wparam, lparam).ok()?;
                    // WM_DRAWITEM / WM_MEASUREITEM 已处理时按约定返回 TRUE
                    Some(LRESULT((msg != WM_INITMENUPOPUP) as isize))
                }
            }
        });
        if let Some(result) = handled {
            return result;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// 弹出系统原生右键菜单并执行所选命令。(x, y) 为物理屏幕坐标。
pub fn show_native_menu(owner_raw: isize, ids: &[String], x: i32, y: i32) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let owner = HWND(owner_raw as *mut _);
    unsafe {
        // SHL-01：先验证真实父项身份；混选用绝对项聚合，绝不混用 child PIDL。
        // selection 的 RAII 保持 PIDL 存活至菜单关闭，也覆盖所有提前返回路径。
        let selection = ShellSelection::parse(ids).inspect_err(|e| {
            show_selection_error(Some(owner), e);
        })?;
        let icm: IContextMenu = selection.context_menu(owner).inspect_err(|e| {
            show_selection_error(Some(owner), e);
        })?;
        let menu: HMENU = CreatePopupMenu().map_err(|e| e.to_string())?;
        const ID_FIRST: u32 = 1;
        const ID_LAST: u32 = 0x7FFF;
        if icm
            .QueryContextMenu(menu, 0, ID_FIRST, ID_LAST, CMF_NORMAL)
            .is_err()
        {
            let _ = DestroyMenu(menu);
            show_selection_error(Some(owner), "QueryContextMenu failed");
            return Err("QueryContextMenu failed".into());
        }

        // 4) 弹出（TPM_RETURNCMD：返回值即命令 id）
        // FIX-025：模态前注册 IContextMenu3（优先）/ IContextMenu2，
        // owner_proc 借此把 WM_INITMENUPOPUP 等转发给 shell 扩展填充级联子菜单
        MENU_FILTER.with(|cell| {
            *cell.borrow_mut() = icm
                .cast::<IContextMenu3>()
                .ok()
                .map(MenuFilter::M3)
                .or_else(|| icm.cast::<IContextMenu2>().ok().map(MenuFilter::M2));
        });
        let previous_foreground = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD).0,
            x,
            y,
            owner,
            None,
        );
        MENU_FILTER.with(|cell| {
            cell.borrow_mut().take();
        });
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));

        if cmd.0 == 0 {
            restore_cancelled_menu_focus(owner, previous_foreground);
        }

        if cmd.0 > 0 {
            let info = CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: owner,
                lpVerb: PCSTR((cmd.0 as u32 - ID_FIRST) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            // FIX-020/021：复制/剪切放上剪贴板的数据对象活在本 STA，
            // 粘贴方的 GetData 由 worker 消息泵服务（勿在此做 OleFlushClipboard
            // ——同步渲染全部格式可能被慢格式拖住，v1.1.2 曾因此类同步等待卡死流水线）。
            if let Err(e) = icm.InvokeCommand(&info) {
                tracing::warn!(error = %e, "InvokeCommand failed");
            }
        }

        let _ = DestroyMenu(menu);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hwnd(value: usize) -> HWND { HWND(value as *mut _) }

    #[test]
    fn cancelled_menu_can_return_focus_from_hidden_owner_or_empty_foreground() {
        for current in [HWND::default(), hwnd(1)] {
            assert_eq!(cancellation_focus_target(true, current, hwnd(1), hwnd(2), true, true), Some(hwnd(2)));
        }
    }

    #[test]
    fn menu_cancellation_never_takes_focus_from_another_window() {
        assert_eq!(cancellation_focus_target(true, hwnd(3), hwnd(1), hwnd(2), true, true), None);
        assert_eq!(cancellation_focus_target(true, hwnd(2), hwnd(1), hwnd(2), true, true), None);
    }

    #[test]
    fn menu_commands_and_invalid_or_foreign_previous_windows_are_not_restored() {
        assert_eq!(cancellation_focus_target(false, hwnd(1), hwnd(1), hwnd(2), true, true), None);
        assert_eq!(cancellation_focus_target(true, hwnd(1), hwnd(1), hwnd(2), false, true), None);
        assert_eq!(cancellation_focus_target(true, hwnd(1), hwnd(1), hwnd(2), true, false), None);
        assert_eq!(cancellation_focus_target(true, hwnd(1), hwnd(1), hwnd(1), true, true), None);
    }
}
