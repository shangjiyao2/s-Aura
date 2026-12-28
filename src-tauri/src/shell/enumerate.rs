//! 桌面项枚举（架构 §3.4，需求 P0-1）：
//! 用户桌面 + 公共桌面文件项（fs 枚举 + Shell 显示名），
//! 以及"此电脑""回收站"两个常用虚拟项（settings.manageSystemIcons 控制）。

use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use parking_lot::Mutex;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_PublicDesktop, IShellItem, SHCreateItemFromParsingName,
    SHGetFileInfoW, SHGetKnownFolderPath, KF_FLAG_DEFAULT, SHFILEINFOW, SHGFI_DISPLAYNAME,
    SIGDN_NORMALDISPLAY,
};

use crate::config::DesktopItem;

/// 桌面虚拟项：此电脑、回收站（P0 范围，其余 P2 再扩展）。
pub(super) const VIRTUAL_ITEMS: &[&str] = &[
    "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", // This PC
    "::{645FF040-5081-101B-9F08-00AA002F954E}", // Recycle Bin
];

pub fn desktop_items(include_virtual: bool) -> Vec<DesktopItem> {
    let mut items = Vec::new();
    let current_roots = desktop_dirs();
    let previous = desktop_roots().lock().clone();
    let mut roots = current_roots.clone();
    // KnownFolder 解析暂时失败时仍保留此前已知来源，最多两个桌面根。
    if roots.len() < 2 {
        for root in previous.keys() {
            if roots.len() == 2 { break; }
            if !roots.contains(root) { roots.push(root.clone()); }
        }
    }
    let mut next = HashMap::new();
    for dir in roots {
        let snapshot = read_root(&dir);
        if !snapshot.status.is_complete() {
            tracing::warn!(root = %dir.display(), status = ?snapshot.status, "desktop snapshot incomplete; retaining unconfirmed entries");
        }
        let retained = reconcile_root(snapshot, previous.get(&dir).map(Vec::as_slice).unwrap_or(&[]));
        items.extend(retained.iter().cloned());
        next.insert(dir, retained);
    }
    *desktop_roots().lock() = next;
    if include_virtual {
        for parse_name in VIRTUAL_ITEMS {
            if let Some(item) = virtual_item(parse_name) {
                items.push(item);
            }
        }
    }
    items.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
    items
}

fn desktop_roots() -> &'static Mutex<HashMap<PathBuf, Vec<DesktopItem>>> {
    static ROOTS: OnceLock<Mutex<HashMap<PathBuf, Vec<DesktopItem>>>> = OnceLock::new();
    ROOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotStatus { SuccessEmpty, SuccessWithItems, Partial, Unavailable, AccessDenied }
impl SnapshotStatus {
    fn is_complete(self) -> bool { matches!(self, Self::SuccessEmpty | Self::SuccessWithItems) }
}
struct RootSnapshot { status: SnapshotStatus, items: Vec<DesktopItem> }

fn reconcile_root(snapshot: RootSnapshot, previous: &[DesktopItem]) -> Vec<DesktopItem> {
    if snapshot.status.is_complete() { return snapshot.items; }
    let mut by_id: HashMap<String, DesktopItem> = previous.iter().cloned().map(|item| (item.id.clone(), item)).collect();
    for item in snapshot.items { by_id.insert(item.id.clone(), item); }
    by_id.into_values().collect()
}

pub fn desktop_dirs() -> Vec<PathBuf> {
    [FOLDERID_Desktop, FOLDERID_PublicDesktop]
        .iter()
        .filter_map(|id| unsafe {
            let pwstr = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let path = PathBuf::from(String::from_utf16_lossy(pwstr.as_wide()));
            windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.as_ptr() as *const _));
            Some(path)
        })
        .collect()
}

fn read_root(dir: &Path) -> RootSnapshot {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return RootSnapshot {
            status: if error.kind() == std::io::ErrorKind::PermissionDenied { SnapshotStatus::AccessDenied } else { SnapshotStatus::Unavailable },
            items: Vec::new(),
        },
    };
    let mut out = Vec::new();
    let mut partial = false;
    for entry in entries {
        let entry = match entry { Ok(entry) => entry, Err(_) => { partial = true; continue; } };
        let path = entry.path();
        let meta = match entry.metadata() { Ok(meta) => meta, Err(_) => { partial = true; continue; } };
        // 跳过隐藏/系统文件（desktop.ini 等）
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if meta.file_attributes() & (HIDDEN | SYSTEM) != 0 {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let kind = if meta.is_dir() {
            "folder"
        } else if ext == "lnk" || ext == "url" {
            "lnk"
        } else {
            "file"
        };
        let path_str = path.to_string_lossy().to_string();
        out.push(DesktopItem {
            id: path_str.clone(),
            kind: kind.into(),
            display_name: shell_display_name(&path)
                .unwrap_or_else(|| entry.file_name().to_string_lossy().to_string()),
            path: path_str,
            ext,
            is_broken: false,
            size: (!meta.is_dir()).then_some(meta.file_size()),
            modified: metadata_modified(&meta),
            version: metadata_version(&meta),
        });
    }
    RootSnapshot { status: if partial { SnapshotStatus::Partial } else if out.is_empty() { SnapshotStatus::SuccessEmpty } else { SnapshotStatus::SuccessWithItems }, items: out }
}

fn metadata_modified(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|duration| duration.as_secs())
}

pub(super) fn metadata_version(meta: &std::fs::Metadata) -> String {
    // Windows 目录枚举的大小恒为0，句柄查询却可能返回目录索引占用，不能据此误判变更。
    let size = if meta.is_dir() { 0 } else { meta.file_size() };
    format!("{}:{}:{}:{}", meta.creation_time(), meta.last_write_time(), size, meta.file_attributes())
}

/// Shell 显示名：尊重系统"隐藏已知类型扩展名"设置，.lnk 不带扩展名等。
fn shell_display_name(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = info
        .szDisplayName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.szDisplayName.len());
    Some(String::from_utf16_lossy(&info.szDisplayName[..len]))
}

pub(super) fn virtual_item(parse_name: &str) -> Option<DesktopItem> {
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(parse_name), None).ok()?;
        let display = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = String::from_utf16_lossy(display.as_wide());
        windows::Win32::System::Com::CoTaskMemFree(Some(display.as_ptr() as *const _));
        Some(DesktopItem {
            id: parse_name.into(),
            kind: "virtual".into(),
            path: parse_name.into(),
            display_name: name,
            ext: String::new(),
            is_broken: false,
            ..Default::default()
        })
    }
}

/// v1.2 文件夹传送门枚举（架构 §13.2，需求 FP-2/5/6）：
/// 目标文件夹顶层内容，跳过隐藏/系统项，文件夹恒前 + 按 sort 排序
/// （名称用 StrCmpLogicalW 自然排序，与资源管理器一致），
/// 截前 PORTAL_MAX_ITEMS 项；total 为截断前总数。失败（路径不存在等）返回 None。
/// 性能（审计 v1.2 P2-4）：Shell 显示名仅对截断后 ≤500 项获取，
/// 排序键用文件系统名，万级目录不再逐项调 SHGetFileInfoW。
pub fn portal_items(dir: &Path, sort: &str) -> Option<(Vec<DesktopItem>, usize)> {
    use windows::Win32::UI::Shell::StrCmpLogicalW;
    struct Row {
        path: PathBuf,
        file_name: std::ffi::OsString,
        /// 文件名宽字符（带 NUL，自然排序比较键）
        wide: Vec<u16>,
        is_dir: bool,
        ext: String,
        mtime: u64,
        size: u64,
        version: String,
        modified: Option<u64>,
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut rows: Vec<Row> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if meta.file_attributes() & (HIDDEN | SYSTEM) != 0 {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let file_name = entry.file_name();
        let wide: Vec<u16> = file_name.encode_wide().chain(std::iter::once(0)).collect();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        rows.push(Row {
            path,
            file_name,
            wide,
            is_dir: meta.is_dir(),
            ext,
            mtime,
            size: meta.file_size(),
            version: metadata_version(&meta),
            modified: metadata_modified(&meta),
        });
    }
    let total = rows.len();
    let natural = |a: &Row, b: &Row| -> std::cmp::Ordering {
        let r = unsafe { StrCmpLogicalW(PCWSTR(a.wide.as_ptr()), PCWSTR(b.wide.as_ptr())) };
        r.cmp(&0)
    };
    // 文件夹恒前；同类内按 sort 排序，名称自然序为最终决胜键保证稳定
    rows.sort_by(|a, b| {
        let dir_ord = b.is_dir.cmp(&a.is_dir);
        if dir_ord != std::cmp::Ordering::Equal {
            return dir_ord;
        }
        let key_ord = match sort {
            "mtime" => b.mtime.cmp(&a.mtime), // 新在前
            "size" => b.size.cmp(&a.size),    // 大在前
            "type" => a.ext.cmp(&b.ext),
            _ => std::cmp::Ordering::Equal,
        };
        key_ord.then_with(|| natural(a, b))
    });
    rows.truncate(crate::config::PORTAL_MAX_ITEMS);
    let items = rows
        .into_iter()
        .map(|r| {
            let kind = if r.is_dir {
                "folder"
            } else if r.ext == "lnk" || r.ext == "url" {
                "lnk"
            } else {
                "file"
            };
            let path_str = r.path.to_string_lossy().to_string();
            DesktopItem {
                id: path_str.clone(),
                kind: kind.into(),
                display_name: shell_display_name(&r.path)
                    .unwrap_or_else(|| r.file_name.to_string_lossy().to_string()),
                path: path_str,
                ext: r.ext,
                is_broken: false,
                size: (!r.is_dir).then_some(r.size),
                modified: r.modified,
                version: r.version,
            }
        })
        .collect();
    Some((items, total))
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;
    fn item(id: &str, version: &str) -> DesktopItem {
        DesktopItem { id: id.into(), path: id.into(), version: version.into(), ..Default::default() }
    }
    #[test]
    fn inaccessible_root_retains_previous_items() {
        for status in [SnapshotStatus::Unavailable, SnapshotStatus::AccessDenied] {
            let result = reconcile_root(RootSnapshot { status, items: Vec::new() }, &[item("a", "old")]);
            assert_eq!(result, vec![item("a", "old")]);
        }
    }
    #[test]
    fn partial_read_upserts_observed_items_without_pruning_unknowns() {
        let result = reconcile_root(RootSnapshot { status: SnapshotStatus::Partial, items: vec![item("a", "new")] },
            &[item("a", "old"), item("b", "old")]);
        assert!(result.contains(&item("a", "new"))); assert!(result.contains(&item("b", "old")));
        assert_eq!(result.len(), 2);
    }
    #[test]
    fn successful_empty_root_is_authoritative() {
        assert!(reconcile_root(RootSnapshot { status: SnapshotStatus::SuccessEmpty, items: Vec::new() },
            &[item("a", "old")]).is_empty());
    }
    #[test]
    fn failed_public_root_does_not_remove_personal_entries() {
        let personal = reconcile_root(RootSnapshot { status: SnapshotStatus::SuccessWithItems, items: vec![item("personal", "new")] }, &[]);
        let public = reconcile_root(RootSnapshot { status: SnapshotStatus::AccessDenied, items: Vec::new() }, &[item("public", "old")]);
        assert_eq!(personal.into_iter().chain(public).count(), 2);
    }
}
