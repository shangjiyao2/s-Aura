//! 物理归档的文件身份与无覆盖移动。路径和显示版本不授权恢复。
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};

const REPARSE: u32 = 0x400;
const DELETE: u32 = 0x10000;
#[repr(C)]
struct IoStatus {
    status: isize,
    information: usize,
}
#[link(name = "ntdll")]
extern "system" {
    fn NtSetInformationFile(
        file: HANDLE,
        status: *mut IoStatus,
        information: *const core::ffi::c_void,
        length: u32,
        class: u32,
    ) -> i32;
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Object {
    pub volume: u32,
    pub file_id: u64,
    pub size: u64,
    pub modified: u64,
    pub directory: bool,
    pub attributes: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub relative: String,
    pub object: Object,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub object: Object,
    pub tree: Vec<Member>,
}
impl Stamp {
    pub fn same_object(&self, other: &Self) -> bool {
        self.object.volume == other.object.volume
            && self.object.file_id == other.object.file_id
            && self.object.directory == other.object.directory
    }
    pub fn bytes(&self) -> u64 {
        if self.object.directory {
            self.tree
                .iter()
                .filter(|m| !m.object.directory)
                .map(|m| m.object.size)
                .sum()
        } else {
            self.object.size
        }
    }
}

pub fn under(path: &Path, root: &Path) -> bool {
    let path: Vec<_> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let root: Vec<_> = root
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    path.starts_with(&root)
}
pub fn equal_path(a: &Path, b: &Path) -> bool {
    under(a, b) && under(b, a)
}

fn open(path: &Path, exclusive: bool) -> Result<File, String> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0 | if exclusive { DELETE } else { 0 })
        .share_mode(if exclusive {
            FILE_SHARE_READ.0
        } else {
            FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0
        })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    object(&file)?;
    Ok(file)
}
fn object(file: &File) -> Result<Object, String> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|e| e.to_string())?;
    if info.dwFileAttributes & REPARSE != 0 {
        return Err("Reparse points are not eligible for physical archive".into());
    }
    if info.dwVolumeSerialNumber == 0 || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0) {
        return Err("Filesystem did not provide a stable file identity; archive refused".into());
    }
    Ok(Object {
        volume: info.dwVolumeSerialNumber,
        file_id: (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
        size: (info.nFileSizeHigh as u64) << 32 | info.nFileSizeLow as u64,
        modified: (info.ftLastWriteTime.dwHighDateTime as u64) << 32
            | info.ftLastWriteTime.dwLowDateTime as u64,
        directory: info.dwFileAttributes & 0x10 != 0,
        attributes: info.dwFileAttributes,
    })
}
pub fn normalized(path: &Path) -> Result<PathBuf, String> {
    let value = path.to_string_lossy();
    let text = value.strip_prefix(r"\\?\").unwrap_or(&value);
    let path = PathBuf::from(text);
    let mut components = path.components();
    if !matches!(components.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        || !path.is_absolute()
        || components.any(|c| {
            matches!(c, Component::ParentDir | Component::CurDir)
                || c.as_os_str().to_string_lossy().contains(':')
        })
    {
        return Err("Use an absolute local path without device names, streams or traversal".into());
    }
    Ok(path)
}
/// 持有所有祖先目录的无删除共享句柄，防止路径被改名或换成重解析点。
pub fn pin_directory(path: &Path) -> Result<(PathBuf, Vec<File>), String> {
    let path = normalized(path)?;
    let mut pinned = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        if current.is_absolute() {
            let f = open(&current, false)?;
            if !object(&f)?.directory {
                return Err("Archive path ancestor is not a directory".into());
            }
            pinned.push(f);
        }
    }
    Ok((path, pinned))
}
pub fn canonical_directory(path: &Path) -> Result<PathBuf, String> {
    let (path, _pins) = pin_directory(path)?;
    normalized(&std::fs::canonicalize(path).map_err(|e| e.to_string())?)
}

/// 父目录身份在租约存活期间核验；目录读取权限使无删除共享生效，
/// 防止目录被重命名/替换，目标通过句柄相对名称提交。
pub fn pin_verified_directory(
    path: &Path,
    expected: &Stamp,
) -> Result<(PathBuf, Vec<File>), String> {
    let path = normalized(path)?;
    let mut pins = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        if current.is_absolute() {
            let file = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES.0 | 1)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(&current)
                .map_err(|e| format!("Cannot pin verified directory {}: {e}", current.display()))?;
            if !object(&file)?.directory {
                return Err("Archive path ancestor is not a directory".into());
            }
            pins.push(file);
        }
    }
    let actual = Stamp {
        object: object(pins.last().ok_or("Parent directory handle missing")?)?,
        tree: Vec::new(),
    };
    if !actual.object.directory || !expected.same_object(&actual) {
        return Err("Parent directory identity changed; archive move refused".into());
    }
    Ok((path, pins))
}
pub fn capture_object(path: &Path) -> Result<Stamp, String> {
    let f = open(path, false)?;
    Ok(Stamp {
        object: object(&f)?,
        tree: Vec::new(),
    })
}
fn scan(
    path: &Path,
    root: &Path,
    tree: &mut Vec<Member>,
    holds: &mut Vec<File>,
    depth: usize,
    exclusive: bool,
) -> Result<(), String> {
    if depth > 32 || tree.len() > 20_000 {
        return Err("Archive folder exceeds the bounded scan budget".into());
    }
    let mut entries = std::fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if tree.len() >= 20_000 {
            return Err("Archive folder exceeds the bounded scan budget".into());
        }
        let child = entry.path();
        let file = open(&child, exclusive)?;
        let stamp = object(&file)?;
        let directory = stamp.directory;
        tree.push(Member {
            relative: child
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .to_string(),
            object: stamp,
        });
        holds.push(file);
        if directory {
            scan(&child, root, tree, holds, depth + 1, exclusive)?;
        }
    }
    Ok(())
}
pub fn capture(path: &Path) -> Result<Stamp, String> {
    let parent = path
        .parent()
        .ok_or("Archive source needs a parent directory")?;
    let _pins = pin_directory(parent)?;
    let file = open(path, false)?;
    let root = object(&file)?;
    let mut tree = Vec::new();
    if root.directory {
        scan(path, path, &mut tree, &mut Vec::new(), 0, false)?;
    }
    Ok(Stamp { object: root, tree })
}
pub fn verify(path: &Path, expected: &Stamp) -> Result<bool, String> {
    capture(path).map(|actual| actual == *expected)
}
pub fn same_volume(source: &Path, parent: &Path) -> Result<bool, String> {
    Ok(capture_object(source)?.object.volume == capture_object(parent)?.object.volume)
}

pub fn move_checked(
    source: &Path,
    destination: &Path,
    expected: &Stamp,
    expected_source_parent: &Stamp,
    expected_target_parent: &Stamp,
) -> Result<Stamp, String> {
    let source = normalized(source)?;
    let destination = normalized(destination)?;
    let _source_pins = pin_verified_directory(
        source.parent().ok_or("Source parent missing")?,
        expected_source_parent,
    )?;
    let _dest_pins = pin_verified_directory(
        destination.parent().ok_or("Destination parent missing")?,
        expected_target_parent,
    )?;
    if destination.exists() {
        return Err("Destination exists; no file was overwritten".into());
    }
    if expected.object.directory && under(&destination, &source) {
        return Err("Cannot move a directory into its own tree".into());
    }
    let file = open(&source, true)?;
    let root = object(&file)?;
    let mut tree = Vec::new();
    let mut holds = Vec::new();
    if root.directory {
        scan(&source, &source, &mut tree, &mut holds, 0, true)?;
    }
    if (Stamp {
        object: root.clone(),
        tree: tree.clone(),
    }) != *expected
    {
        return Err("Source identity or contents changed; refresh the archive preview".into());
    }
    if root.attributes & 1 != 0 {
        return Err("Read-only source was left in place".into());
    }
    if root.volume != capture_object(destination.parent().unwrap())?.object.volume {
        return Err(
            "Cross-volume physical archive is not supported; choose a folder on the source volume"
                .into(),
        );
    }
    use std::os::windows::ffi::OsStrExt;
    let name: Vec<u16> = destination
        .file_name()
        .ok_or("Destination filename missing")?
        .encode_wide()
        .collect();
    let offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let length = offset + name.len() * 2;
    let mut buffer = vec![0u64; (length + 7) / 8];
    let rename = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // Windows 不允许以拒绝 DELETE 共享的子项句柄重命名祖先目录；提交前释放
    // 子项句柄，根对象句柄仍被固定。若子项随后变更，原 tree 凭据会拒绝撤销，
    // 不覆盖或删除内容。本功能不把目录重命名声称为内容冻结事务。
    drop(holds);
    unsafe {
        (*rename).RootDirectory = HANDLE(
            _dest_pins
                .1
                .last()
                .ok_or("Target directory handle missing")?
                .as_raw_handle(),
        );
        (*rename).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buffer.as_mut_ptr().cast::<u8>().add(offset).cast(),
            name.len(),
        );
        // Win32 SetFileInformationByHandle 拒绝非空 RootDirectory；使用同构的
        // FILE_RENAME_INFORMATION (class 10)，直接绑定已核验的目标目录句柄。
        let mut status = IoStatus {
            status: 0,
            information: 0,
        };
        let result = NtSetInformationFile(
            HANDLE(file.as_raw_handle()),
            &mut status,
            buffer.as_ptr().cast(),
            length as u32,
            10,
        );
        if result < 0 {
            return Err(format!(
                "Atomic archive move {} -> {} failed (NTSTATUS 0x{:08X})",
                source.display(),
                destination.display(),
                result as u32
            ));
        }
    }
    // 同卷句柄重命名保留 object/tree 身份；不重新按路径猜测结果。
    Ok(Stamp {
        object: object(&file)?,
        tree,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_after_parent_check_is_rejected_by_atomic_move() {
        let f = Fixture::new();
        let parent = f.0.join("desktop");
        let archive = f.0.join("archive");
        std::fs::create_dir(&parent).unwrap();
        std::fs::create_dir(&archive).unwrap();
        let file = archive.join("a.txt");
        std::fs::write(&file, "original").unwrap();
        let stamp = capture(&file).unwrap();
        let parent_stamp = capture_object(&parent).unwrap();
        let archive_stamp = capture_object(&archive).unwrap();
        std::fs::rename(&parent, f.0.join("old-desktop")).unwrap();
        std::fs::create_dir(&parent).unwrap();
        assert!(move_checked(
            &file,
            &parent.join("a.txt"),
            &stamp,
            &archive_stamp,
            &parent_stamp
        )
        .is_err());
        assert!(file.exists());
        assert!(!parent.join("a.txt").exists());
    }
    #[test]
    fn verified_directory_lease_prevents_parent_rename() {
        let f = Fixture::new();
        let parent = f.0.join("parent");
        std::fs::create_dir(&parent).unwrap();
        let stamp = capture_object(&parent).unwrap();
        let _lease = pin_verified_directory(&parent, &stamp).unwrap();
        assert!(std::fs::rename(&parent, f.0.join("replacement")).is_err());
    }
    #[test]
    fn replaced_source_parent_is_rejected_even_when_file_identity_matches() {
        let f = Fixture::new();
        let parent = f.0.join("desktop");
        let archive = f.0.join("archive");
        std::fs::create_dir(&parent).unwrap();
        std::fs::create_dir(&archive).unwrap();
        let file = parent.join("a.txt");
        std::fs::write(&file, "source").unwrap();
        let stamp = capture(&file).unwrap();
        let parent_stamp = capture_object(&parent).unwrap();
        let target_stamp = capture_object(&archive).unwrap();
        std::fs::rename(&parent, f.0.join("old")).unwrap();
        std::fs::create_dir(&parent).unwrap();
        std::fs::rename(f.0.join("old/a.txt"), &file).unwrap();
        assert!(verify(&file, &stamp).unwrap());
        assert!(move_checked(
            &file,
            &archive.join("a.txt"),
            &stamp,
            &parent_stamp,
            &target_stamp
        )
        .is_err());
        assert!(file.exists());
    }
    fn move_current(source: &Path, destination: &Path, expected: &Stamp) -> Result<Stamp, String> {
        let source_parent = capture_object(source.parent().unwrap())?;
        let target_parent = capture_object(destination.parent().unwrap())?;
        move_checked(
            source,
            destination,
            expected,
            &source_parent,
            &target_parent,
        )
    }
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .join(".smoke-test")
                .join(format!("archive-identity-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn file_round_trip_preserves_identity_and_contents() {
        let f = Fixture::new();
        let source = f.0.join("a.txt");
        let dest = f.0.join("b.txt");
        std::fs::write(&source, "content").unwrap();
        let old = capture(&source).unwrap();
        let receipt = move_current(&source, &dest, &old).unwrap();
        assert!(!source.exists());
        assert!(verify(&dest, &receipt).unwrap());
        move_current(&dest, &source, &receipt).unwrap();
        assert_eq!(std::fs::read_to_string(source).unwrap(), "content");
    }
    #[test]
    fn folder_round_trip_preserves_children() {
        let f = Fixture::new();
        let source = f.0.join("folder");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("a.txt"), "content").unwrap();
        let stamp = capture(&source).unwrap();
        let dest = f.0.join("archived");
        let receipt = move_current(&source, &dest, &stamp).unwrap();
        assert!(verify(&dest, &receipt).unwrap());
        move_current(&dest, &source, &receipt).unwrap();
        assert!(source.join("a.txt").exists());
    }
    #[test]
    fn name_collision_cannot_overwrite_foreign_file() {
        let f = Fixture::new();
        let source = f.0.join("a");
        let dest = f.0.join("b");
        std::fs::write(&source, "source").unwrap();
        std::fs::write(&dest, "foreign").unwrap();
        assert!(move_current(&source, &dest, &capture(&source).unwrap()).is_err());
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "foreign");
        assert!(source.exists());
    }
    #[test]
    fn same_path_replacement_is_not_authorized() {
        let f = Fixture::new();
        let source = f.0.join("a");
        std::fs::write(&source, "original").unwrap();
        let stamp = capture(&source).unwrap();
        std::fs::rename(&source, f.0.join("saved")).unwrap();
        std::fs::write(&source, "foreign!").unwrap();
        assert!(!verify(&source, &stamp).unwrap());
        assert!(move_current(&source, &f.0.join("b"), &stamp).is_err());
        assert!(source.exists());
    }
    #[test]
    fn edited_folder_receipt_cannot_restore() {
        let f = Fixture::new();
        let source = f.0.join("folder");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("a"), "x").unwrap();
        let stamp = capture(&source).unwrap();
        std::fs::write(source.join("a"), "changed").unwrap();
        assert!(!verify(&source, &stamp).unwrap());
    }
    #[test]
    fn traversal_stream_and_network_paths_are_rejected() {
        assert!(normalized(Path::new(r"C:older..escape")).is_err());
        assert!(normalized(Path::new(r"C:a:stream")).is_err());
        assert!(normalized(Path::new(r"\hostshare")).is_err());
    }
}
