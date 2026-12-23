//! 手势专用的已有窗口切换；搜索原启动入口不受影响。
use super::{normalize_path, CatalogEntry, LaunchTarget};
use std::collections::{HashMap, HashSet};
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow,
    ShowWindowAsync, GWL_EXSTYLE, SW_RESTORE, WS_EX_TOOLWINDOW,
};

// Windows 10/11 的只读包身份查询，复用已有 kernel32 链接，不新增依赖。
#[link(name = "kernel32")]
extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, length: *mut u32, id: *mut u16) -> u32;
}

#[derive(Debug, PartialEq)]
enum Identity {
    Executable(String),
    Packaged(String),
    Unsupported,
}

fn identity(entry: &CatalogEntry) -> Identity {
    if let Some(encoded) = entry.identity.strip_prefix("desktop:") {
        if let Ok((path, _, _)) = serde_json::from_str::<(String, String, String)>(encoded) {
            return Identity::Executable(normalize_path(&path));
        }
    }
    if let LaunchTarget::Packaged { aumid } = &entry.target {
        return Identity::Packaged(aumid.clone());
    }
    if let Some(value) = entry.identity.strip_prefix("packaged:") {
        return Identity::Packaged(value.split(':').next().unwrap_or(value).to_string());
    }
    Identity::Unsupported
}

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn process_matches(pid: u32, target: &Identity) -> bool {
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return false;
    };
    let process = Process(process);
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    match target {
        Identity::Executable(path) => unsafe {
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
            .is_ok()
                && normalize_path(&String::from_utf16_lossy(&buffer[..length as usize])) == *path
        },
        Identity::Packaged(aumid) => unsafe {
            GetApplicationUserModelId(process.0, &mut length, buffer.as_mut_ptr()) == 0
                && length <= buffer.len() as u32
                && String::from_utf16_lossy(&buffer[..length.saturating_sub(1) as usize]) == *aumid
        },
        Identity::Unsupported => false,
    }
}

struct Search {
    target: Identity,
    matched: Option<HWND>,
    cache: HashMap<u32, bool>,
}
impl Search {
    fn matches(&mut self, pid: u32) -> bool {
        *self
            .cache
            .entry(pid)
            .or_insert_with(|| process_matches(pid, &self.target))
    }
}

unsafe extern "system" fn child_processes(hwnd: HWND, value: LPARAM) -> BOOL {
    let pids = &mut *(value.0 as *mut HashSet<u32>);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pids.len() < 32 {
        pids.insert(pid);
    }
    (pids.len() < 32).into()
}

unsafe extern "system" fn candidate(hwnd: HWND, value: LPARAM) -> BOOL {
    let search = &mut *(value.0 as *mut Search);
    if !IsWindowVisible(hwnd).as_bool()
        || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
    {
        return true.into();
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut _ as *mut _,
        std::mem::size_of::<u32>() as u32,
    )
    .is_err()
        || cloaked != 0
    {
        return true.into();
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let mut matches = search.matches(pid);
    // 某些商店应用的顶层框架进程不同，按子窗口进程的完整 AUMID 匹配。
    if !matches && matches!(search.target, Identity::Packaged(_)) {
        let mut pids = HashSet::new();
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(child_processes),
            LPARAM(&mut pids as *mut _ as isize),
        );
        matches = pids.into_iter().any(|pid| search.matches(pid));
    }
    if matches {
        search.matched = Some(hwnd);
        return false.into();
    }
    true.into()
}

/// EnumWindows 按前台顺序选择首个匹配的可见窗口；切换失败不再启动新进程。
pub(super) fn switch_existing(entry: &CatalogEntry) -> Result<bool, String> {
    let target = identity(entry);
    if target == Identity::Unsupported {
        return Ok(false);
    }
    let mut search = Search {
        target,
        matched: None,
        cache: HashMap::new(),
    };
    let enumerated =
        unsafe { EnumWindows(Some(candidate), LPARAM(&mut search as *mut _ as isize)) };
    let Some(hwnd) = search.matched else {
        enumerated.map_err(|error| format!("查找应用窗口失败：{error}"))?;
        return Ok(false);
    };
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err("应用窗口已关闭，请重新绘制手势".into());
        }
        if IsIconic(hwnd).as_bool() && !ShowWindowAsync(hwnd, SW_RESTORE).as_bool() {
            return Err(format!(
                "无法还原应用窗口：{}",
                windows::core::Error::from_win32()
            ));
        }
        let accepted = SetForegroundWindow(hwnd).as_bool();
        if accepted || GetForegroundWindow() == hwnd {
            return Ok(true);
        }
    }
    Err("Windows 未允许切到该应用；未重复启动，请点击应用窗口后重试".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::desktop_identity;
    #[test]
    fn window_matching_uses_executable_or_package_identity_not_display_name() {
        let entry = CatalogEntry::new(
            "same name".into(),
            "custom",
            "C:/Links/Editor.lnk".into(),
            LaunchTarget::File {
                path: "C:/Links/Editor.lnk".into(),
            },
            desktop_identity("C:/Apps/Editor.exe", "--profile work", "C:/Work"),
        );
        assert_eq!(
            identity(&entry),
            Identity::Executable(normalize_path("C:/Apps/Editor.exe"))
        );
        let entry = CatalogEntry::new(
            "same name".into(),
            "windows",
            "".into(),
            LaunchTarget::Packaged {
                aumid: "Package!App".into(),
            },
            "packaged:Package!App".into(),
        );
        assert_eq!(identity(&entry), Identity::Packaged("Package!App".into()));
    }
}
