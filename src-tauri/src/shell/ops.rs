//! 文件操作（需求 P0-5）：启动、重命名、删除（回收站）。全部走 Shell 语义。

use std::os::windows::ffi::OsStrExt;

use super::transfer::TransferObserver;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName,
    ShellExecuteExW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// 双击启动：等价资源管理器默认动作（open verb）。
pub fn launch(id: &str) -> Result<(), String> {
    let file: Vec<u16> = std::ffi::OsStr::new(id)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("launch '{id}': {e}"))
}

/// 重命名：保留撤销记录；必须有对应成功回执，返回 Shell 实际目标而非预测路径。
pub fn rename(id: &str, new_name: &str) -> Result<String, String> {
    unsafe {
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        op.SetOperationFlags(FOF_ALLOWUNDO).map_err(|e| e.to_string())?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(id), None)
            .map_err(|e| format!("parse '{id}': {e}"))?;
        let observer = TransferObserver::new();
        let source = observer.expect(&item)?;
        op.RenameItem(&item, &HSTRING::from(new_name), &observer.sink)
            .map_err(|e| e.to_string())?;
        op.PerformOperations().map_err(|e| format!("rename: {e}"))?;
        let aborted = op.GetAnyOperationsAborted().map_err(|e| e.to_string())?.as_bool();
        observer.completed_target(&source, aborted)
    }
}

/// 删除：进回收站（FOF_ALLOWUNDO），与资源管理器行为一致（需求 R4）。
pub fn delete_to_recycle_bin(ids: &[String]) -> Result<(), String> {
    unsafe {
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION)
            .map_err(|e| e.to_string())?;
        for id in ids {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(id.as_str()), None)
                .map_err(|e| format!("parse '{id}': {e}"))?;
            op.DeleteItem(&item, None).map_err(|e| e.to_string())?;
        }
        op.PerformOperations().map_err(|e| format!("delete: {e}"))
    }
}

/// 外部拖入桌面：普通导入默认移动；OLE 可传入已经协商的复制语义。
/// 已在用户/公共桌面的路径仅逻辑归组。返回实际成功项，禁止用预测路径确认移动。
pub fn import_to_desktop(paths: &[String], copy: bool) -> Result<Vec<String>, String> {
    let desktop_dirs = super::desktop_dirs();
    let dest = desktop_dirs.first().ok_or("desktop dir not found")?.clone();
    let mut result = Vec::new();
    let mut pending = Vec::new();
    for path in paths {
        let parent = std::path::Path::new(path).parent();
        let on_desktop = parent.map(|dir| desktop_dirs.iter().any(|d| d == dir)).unwrap_or(false);
        let index = result.len();
        result.push(path.clone());
        if !on_desktop { pending.push((index, path)); }
    }
    if pending.is_empty() { return Ok(result); }
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
            .map_err(|e| e.to_string())?;
        op.SetOperationFlags(FOF_ALLOWUNDO).map_err(|e| e.to_string())?;
        let observer = TransferObserver::new();
        let dest_item: IShellItem = SHCreateItemFromParsingName(
            &HSTRING::from(dest.to_string_lossy().to_string()), None,
        ).map_err(|e| format!("desktop dir: {e}"))?;
        let mut sources = Vec::new();
        for (index, path) in pending {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_str()), None)
                .map_err(|e| format!("parse '{path}': {e}"))?;
            sources.push((index, observer.expect(&item)?));
            if copy {
                op.CopyItem(&item, &dest_item, None, &observer.sink).map_err(|e| e.to_string())?;
            } else {
                op.MoveItem(&item, &dest_item, None, &observer.sink).map_err(|e| e.to_string())?;
            }
        }
        op.PerformOperations().map_err(|e| format!("import: {e}"))?;
        let aborted = op.GetAnyOperationsAborted().map_err(|e| e.to_string())?.as_bool();
        let completed = observer.finish(aborted)?;
        for (index, source) in sources {
            result[index] = completed.get(&source)
                .ok_or_else(|| format!("missing completed transfer: {source}"))?.clone();
        }
    }
    Ok(result)
}

/// 路径所在卷根（"C:\"）；失败返回 None（部分网络路径等）。
fn volume_of(path: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
    let wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = [0u16; 260];
    unsafe { GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut buf) }.ok()?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]).to_lowercase())
}

/// v1.2 两路径是否同卷（拖入传送门 移动/复制 判定；任一侧无法判卷视为跨卷）。
pub(super) fn same_volume(a: &str, b: &str) -> bool {
    match (volume_of(a), volume_of(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// v1.2 系统文件夹选择框（IFileOpenDialog + FOS_PICKFOLDERS，架构 §13.5）。
/// 在独立短命 STA 线程模态运行（不占 shell 工作线程，审计 v1.2 P2-8）；取消返回 None。
pub fn pick_folder(owner: Option<isize>) -> Option<String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        // 用户取消 → Show 返回 HRESULT(ERROR_CANCELLED)
        dialog.Show(owner.map(|h| HWND(h as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = String::from_utf16_lossy(pwstr.as_wide());
        windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.as_ptr() as *const _));
        Some(path)
    }
}

/// v1.2 外部文件拖入传送门（架构 §13.4，需求 FP-4）：
/// 默认同卷移动、跨卷复制（资源管理器语义）；`force_copy` 由拖放修饰键
/// 强制指定（Ctrl=Some(true) 复制 / Shift=Some(false) 移动，审计 v1.2 P2-7）。
/// 可撤销；已在目标文件夹内的路径跳过。
pub fn import_to_folder(
    paths: &[String],
    dest_dir: &str,
    force_copy: Option<bool>,
) -> Result<(), String> {
    let dest_path = std::path::Path::new(dest_dir);
    let pending: Vec<&String> = paths
        .iter()
        .filter(|p| std::path::Path::new(p.as_str()).parent() != Some(dest_path))
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    unsafe {
        let op: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        op.SetOperationFlags(FOF_ALLOWUNDO).map_err(|e| e.to_string())?;
        let observer = TransferObserver::new();
        let dest_item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(dest_dir), None)
            .map_err(|e| format!("portal dir '{dest_dir}': {e}"))?;
        for p in pending {
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(p.as_str()), None)
                    .map_err(|e| format!("parse '{p}': {e}"))?;
            observer.expect(&item)?;
            let copy = force_copy.unwrap_or_else(|| !same_volume(p, dest_dir));
            if copy {
                op.CopyItem(&item, &dest_item, None, &observer.sink).map_err(|e| e.to_string())?;
            } else {
                op.MoveItem(&item, &dest_item, None, &observer.sink).map_err(|e| e.to_string())?;
            }
        }
        op.PerformOperations().map_err(|e| format!("import to folder: {e}"))?;
        let aborted = op.GetAnyOperationsAborted().map_err(|e| e.to_string())?.as_bool();
        observer.finish(aborted)?;
    }
    Ok(())
}
