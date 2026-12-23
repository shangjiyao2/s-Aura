//! 原始桌面图标位置：在 Shell STA 线程读取真实桌面视图，不按文件枚举顺序推算。
//! 仅用户手动拖动自由桌面图标时允许提交位置；读取不会改变 Explorer 布局。

use std::collections::HashMap;

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IServiceProvider, CLSCTX_LOCAL_SERVER,
};
use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IFolderView2, IShellBrowser, IShellFolder, IShellItem, IShellWindows, SHCreateItemWithParent,
    SID_STopLevelBrowser, ShellWindows, FOLDERVIEWMODE, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_NORMALDISPLAY, SVGIO_ALLVIEW, SVSI_POSITIONITEM, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};

use crate::config::DesktopItem;

#[derive(Debug, Clone, Default)]
pub struct DesktopSnapshot {
    /// 图标左上角的物理屏幕坐标，可包含副屏的负坐标。
    pub positions: HashMap<String, (i32, i32)>,
    pub icon_size: i32,
    pub spacing: (i32, i32),
    /// 真实桌面视图的全部条目，包括用户启用的额外命名空间图标。
    pub items: Vec<DesktopItem>,
}

struct TaskMem<T>(*mut T);

impl<T> Drop for TaskMem<T> {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}

fn api<T>(result: windows::core::Result<T>, operation: &str) -> windows::core::Result<T> {
    result.map_err(|error| windows::core::Error::new(error.code(), format!("{operation}: {error}")))
}

struct DesktopView {
    view: IFolderView2,
    folder: IShellFolder,
    hwnd: HWND,
    _dpi_context: ThreadDpiContext,
}

struct ThreadDpiContext(DPI_AWARENESS_CONTEXT);

impl ThreadDpiContext {
    fn physical() -> windows::core::Result<Self> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.0.is_null() {
            return Err(windows::core::Error::from_win32());
        }
        Ok(Self(previous))
    }
}

impl Drop for ThreadDpiContext {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

impl DesktopView {
    fn open() -> windows::core::Result<Self> {
        // Shell 线程可能早于 Tauri 的 DPI 初始化启动，避免客户区坐标被虚拟化。
        let dpi_context = ThreadDpiContext::physical()?;
        unsafe {
            let windows: IShellWindows = api(
                CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER),
                "create ShellWindows",
            )?;
            let empty = VARIANT::default();
            let mut desktop_hwnd = 0;
            let dispatch = api(
                windows.FindWindowSW(
                    &empty,
                    &empty,
                    SWC_DESKTOP,
                    &mut desktop_hwnd,
                    SWFO_NEEDDISPATCH,
                ),
                "find desktop Shell window",
            )?;
            let provider: IServiceProvider = api(dispatch.cast(), "desktop IServiceProvider")?;
            let browser: IShellBrowser = api(
                provider.QueryService(&SID_STopLevelBrowser),
                "desktop IShellBrowser",
            )?;
            let shell_view = api(browser.QueryActiveShellView(), "active desktop Shell view")?;
            // IShellView 继承 IOleWindow；桌面代理不一定额外暴露其 QueryInterface。
            let hwnd = api(shell_view.GetWindow(), "desktop view HWND")?;
            let view: IFolderView2 = api(shell_view.cast(), "desktop IFolderView2")?;
            let folder: IShellFolder = api(view.GetFolder(), "desktop IShellFolder")?;
            Ok(Self {
                view,
                folder,
                hwnd,
                _dpi_context: dpi_context,
            })
        }
    }

    fn item(&self, index: i32) -> windows::core::Result<TaskMem<ITEMIDLIST>> {
        unsafe {
            let pidl = self.view.Item(index)?;
            if pidl.is_null() {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_UNEXPECTED,
                ));
            }
            Ok(TaskMem(pidl))
        }
    }

    fn item_id(&self, pidl: *const ITEMIDLIST) -> windows::core::Result<String> {
        unsafe {
            let item: IShellItem = api(
                SHCreateItemWithParent(None, &self.folder, pidl),
                "desktop IShellItem from PIDL",
            )?;
            let text = api(
                item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING),
                "desktop item parsing name",
            )?;
            let owned = TaskMem(text.0);
            let result = text.to_string();
            drop(owned);
            Ok(result?)
        }
    }

    fn item_metadata(&self, pidl: *const ITEMIDLIST) -> windows::core::Result<DesktopItem> {
        unsafe {
            let item: IShellItem = api(
                SHCreateItemWithParent(None, &self.folder, pidl),
                "desktop IShellItem from PIDL",
            )?;
            let parsing = api(
                item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING),
                "desktop item parsing name",
            )?;
            let parsing_memory = TaskMem(parsing.0);
            let id = parsing.to_string()?;
            drop(parsing_memory);
            let display = api(
                item.GetDisplayName(SIGDN_NORMALDISPLAY),
                "desktop item display name",
            )?;
            let display_memory = TaskMem(display.0);
            let display_name = display.to_string()?;
            drop(display_memory);
            let attrs = api(
                item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER),
                "desktop item attributes",
            )?;
            let filesystem = attrs.0 & SFGAO_FILESYSTEM.0 != 0;
            let ext = if filesystem {
                std::path::Path::new(&id)
                    .extension()
                    .map(|value| value.to_string_lossy().to_lowercase())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let kind = if !filesystem {
                "virtual"
            } else if attrs.0 & SFGAO_FOLDER.0 != 0 {
                "folder"
            } else if ext == "lnk" || ext == "url" {
                "lnk"
            } else {
                "file"
            };
            Ok(DesktopItem {
                id: id.clone(),
                path: id,
                display_name,
                kind: kind.into(),
                ext,
                is_broken: false, ..Default::default()
            })
        }
    }

    fn screen_position(&self, pidl: *const ITEMIDLIST) -> windows::core::Result<(i32, i32)> {
        unsafe {
            let mut point = self.view.GetItemPosition(pidl)?;
            if !ClientToScreen(self.hwnd, &mut point).as_bool() {
                return Err(windows::core::Error::from_win32());
            }
            Ok((point.x, point.y))
        }
    }
}

pub fn snapshot() -> Result<DesktopSnapshot, String> {
    let read = || -> windows::core::Result<DesktopSnapshot> {
        let desktop = DesktopView::open()?;
        unsafe {
            let mut spacing = POINT::default();
            desktop.view.GetSpacing(&mut spacing)?;
            let mut mode = FOLDERVIEWMODE::default();
            let mut icon_size = 0;
            desktop
                .view
                .GetViewModeAndIconSize(&mut mode, &mut icon_size)?;
            let count = desktop.view.ItemCount(SVGIO_ALLVIEW)?;
            let mut positions = HashMap::new();
            let mut items = Vec::new();
            for index in 0..count {
                let pidl = desktop.item(index)?;
                let item = desktop.item_metadata(pidl.0)?;
                let point = desktop.screen_position(pidl.0)?;
                positions.insert(item.id.clone(), point);
                items.push(item);
            }
            Ok(DesktopSnapshot {
                positions,
                icon_size,
                spacing: (spacing.x, spacing.y),
                items,
            })
        }
    };
    read().map_err(|error| format!("read original desktop positions: {error}"))
}

/// 仅由显式桌面拖拽调用：完整验证身份后，一次提交位置，不移动文件、不关闭自动排列。
pub fn position_items(positions: &[(String, i32, i32)]) -> Result<(), String> {
    if positions.is_empty() {
        return Ok(());
    }
    if positions.len() > 10_000 {
        return Err("too many desktop positions".into());
    }
    let move_items = || -> Result<(), String> {
        let desktop = DesktopView::open().map_err(|error| error.to_string())?;
        let count =
            unsafe { desktop.view.ItemCount(SVGIO_ALLVIEW) }.map_err(|error| error.to_string())?;
        let mut entries = Vec::new();
        for index in 0..count {
            let pidl = desktop.item(index).map_err(|error| error.to_string())?;
            let id = desktop.item_id(pidl.0).map_err(|error| error.to_string())?;
            entries.push((id, pidl));
        }
        let mut pidls = Vec::new();
        let mut points = Vec::new();
        for (index, (id, x, y)) in positions.iter().enumerate() {
            if positions[..index]
                .iter()
                .any(|(previous, _, _)| previous.eq_ignore_ascii_case(id))
            {
                return Err(format!("duplicate desktop item: {id}"));
            }
            let (_, pidl) = entries
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(id))
                .ok_or_else(|| format!("desktop item is no longer present: {id}"))?;
            let mut point = POINT { x: *x, y: *y };
            if !unsafe { ScreenToClient(desktop.hwnd, &mut point) }.as_bool() {
                return Err(windows::core::Error::from_win32().to_string());
            }
            pidls.push(pidl.0 as *const ITEMIDLIST);
            points.push(point);
        }
        unsafe {
            desktop.view.SelectAndPositionItems(
                pidls.len() as u32,
                pidls.as_ptr(),
                Some(points.as_ptr()),
                SVSI_POSITIONITEM.0 as u32,
            )
        }
        .map_err(|error| error.to_string())
    };
    move_items().map_err(|error| format!("position desktop items: {error}"))
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "reads the current Explorer desktop view; does not modify positions"]
    fn real_desktop_snapshot_is_read_only() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .expect("STA initialization");
        }
        let result = super::snapshot();
        let enumerated = crate::shell::enumerate::desktop_items(true);
        unsafe {
            CoUninitialize();
        }
        let snapshot = result.expect("read the Explorer desktop view");
        assert!(snapshot.icon_size > 0);
        assert!(snapshot.spacing.0 > 0 && snapshot.spacing.1 > 0);
        assert_eq!(snapshot.items.len(), snapshot.positions.len());
        assert!(snapshot
            .items
            .iter()
            .all(|item| snapshot.positions.contains_key(&item.id)));
        println!(
            "desktop positions={}, icon_size={}, spacing={:?}",
            snapshot.positions.len(),
            snapshot.icon_size,
            snapshot.spacing
        );
        for (id, point) in snapshot.positions.iter().take(3) {
            println!("{id}: {point:?}");
        }
        let missing: Vec<_> = enumerated.iter().filter(|item| !snapshot.positions.keys()
            .any(|id| id.eq_ignore_ascii_case(&item.id))).map(|item| &item.id).collect();
        println!("filesystem enumeration={}, not in native view={missing:?}", enumerated.len());
    }
}
