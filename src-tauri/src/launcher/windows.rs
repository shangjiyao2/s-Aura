//! Windows 应用来源。COM 对象只存在于短命 STA，启动保持原快捷方式语义。

use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder, FOLDERID_CommonPrograms,
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_PublicDesktop, FileOpenDialog,
    IApplicationActivationManager, IEnumShellItems,
    IFileOpenDialog, IShellItem, IShellItem2, IShellLinkW, SHCreateItemFromParsingName,
    SHGetKnownFolderItem, SHGetKnownFolderPath, ShellExecuteExW, ShellLink, AO_NONE,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
    FOS_PATHMUSTEXIST, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::{desktop_identity, packaged_identity, CatalogEntry, LaunchTarget};

// Windows SDK 属性键；通过 IShellItem2 读取动态分配的完整字符串。
const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};
const LINK_ARGUMENTS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674),
    pid: 100,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn in_sta<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    std::thread::Builder::new()
        .name("launcher-sta".into())
        .spawn(move || {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
                .map_err(|error| format!("初始化应用启动器失败：{error}"))?;
            let _apartment = Apartment;
            work()
        })
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "应用启动器线程异常".to_string())?
}

fn take_string(value: PWSTR) -> String {
    let text = unsafe { value.to_string().unwrap_or_default() };
    unsafe {
        CoTaskMemFree(Some(value.as_ptr() as *const _));
    }
    text
}

fn property(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    unsafe { item.GetString(key) }
        .ok()
        .map(take_string)
        .filter(|value| !value.is_empty())
}

fn display_name(item: &IShellItem) -> Option<String> {
    unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY) }
        .ok()
        .map(take_string)
        .filter(|name| !name.is_empty())
}

fn known_path(id: &GUID) -> Result<PathBuf, String> {
    unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }
        .map(take_string)
        .map(PathBuf::from)
        .map_err(|error| format!("读取开始菜单位置失败：{error}"))
}

pub(super) fn collect() -> Result<Vec<CatalogEntry>, String> {
    in_sta(|| {
        let mut entries = Vec::new();
        for directory in [
            known_path(&FOLDERID_Programs)?,
            known_path(&FOLDERID_CommonPrograms)?,
        ] {
            collect_shortcuts(&directory, &mut entries)?;
        }
        for directory in [
            known_path(&FOLDERID_Desktop)?,
            known_path(&FOLDERID_PublicDesktop)?,
        ] {
            collect_desktop_shortcuts(&directory, &mut entries)?;
        }
        entries.extend(collect_apps_folder()?);
        Ok(entries)
    })
}

fn collect_shortcuts(root: &Path, out: &mut Vec<CatalogEntry>) -> Result<(), String> {
    let mut directories = vec![root.to_path_buf()];
    let mut visited = 0usize;
    while let Some(directory) = directories.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(format!(
                    "读取开始菜单 {} 失败：{error}",
                    directory.display()
                ))
            }
        };
        for entry in entries {
            let entry = entry.map_err(|error| format!("读取开始菜单条目失败：{error}"))?;
            visited += 1;
            if visited > 20000 {
                return Err("开始菜单条目过多，已保留原目录".into());
            }
            let file_type = entry.file_type().map_err(|error| error.to_string())?;
            // 不递归符号链接，防止开始菜单目录形成循环。
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                directories.push(entry.path());
                continue;
            }
            if extension(&entry.path()) != "lnk" {
                continue;
            }
            match file_entry(&entry.path(), "startMenu") {
                Ok(app) => out.push(app),
                Err(error) => {
                    tracing::debug!(file = %entry.path().display(), %error, "skip non-application shortcut")
                }
            }
        }
    }
    Ok(())
}

fn collect_desktop_shortcuts(root: &Path, out: &mut Vec<CatalogEntry>) -> Result<(), String> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("读取桌面 {} 失败：{error}", root.display())),
    };
    let mut visited = 0usize;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取桌面条目失败：{error}"))?;
        visited += 1;
        if visited > 20000 {
            return Err("桌面条目过多，已保留原目录".into());
        }
        let file_type = entry.file_type().map_err(|error| error.to_string())?;
        if !file_type.is_file() || extension(&entry.path()) != "lnk" {
            continue;
        }
        match file_entry(&entry.path(), "desktop") {
            Ok(app) => out.push(app),
            Err(error) => {
                tracing::debug!(file = %entry.path().display(), %error, "skip non-application desktop shortcut")
            }
        }
    }
    Ok(())
}

fn collect_apps_folder() -> Result<Vec<CatalogEntry>, String> {
    let folder: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|error| format!("读取 Windows 应用目录失败：{error}"))?;
    let enumerator: IEnumShellItems = unsafe { folder.BindToHandler(None, &BHID_EnumItems) }
        .map_err(|error| format!("枚举 Windows 应用目录失败：{error}"))?;
    let mut entries = Vec::new();
    loop {
        let mut items = [None];
        let mut fetched = 0;
        unsafe { enumerator.Next(&mut items, Some(&mut fetched)) }
            .map_err(|error| format!("读取 Windows 应用条目失败：{error}"))?;
        if fetched == 0 {
            break;
        }
        if entries.len() >= 10000 {
            return Err("Windows 应用条目过多，已保留原目录".into());
        }
        let Some(item) = items[0].take() else {
            continue;
        };
        let Some(name) = display_name(&item) else {
            continue;
        };
        let Ok(details) = item.cast::<IShellItem2>() else {
            continue;
        };
        let parsing_name = unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING) }
            .ok()
            .map(take_string);
        let app_id = property(&details, &APP_ID);
        if parsing_name.as_deref().map(non_app_uri).unwrap_or(false)
            || app_id.as_deref().map(non_app_uri).unwrap_or(false)
        {
            continue;
        }
        if let Some(aumid) = app_id.as_ref().filter(|id| is_packaged_id(id)) {
            entries.push(CatalogEntry::new(
                name,
                "windows",
                aumid.clone(),
                LaunchTarget::Packaged {
                    aumid: aumid.clone(),
                },
                packaged_identity(aumid),
            ));
            continue;
        }
        let file_path = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
            .ok()
            .map(take_string);
        // 有文件入口时复用快捷方式解析，确保参数和工作目录参与身份。
        if let Some(path) = file_path
            .as_ref()
            .filter(|path| extension(Path::new(path)) == "lnk")
        {
            if let Ok(mut entry) = file_entry(Path::new(path), "windows") {
                entry.name = name;
                entries.push(entry);
                continue;
            }
            // 已知文件系统快捷方式解析失败，不能降级成可启动的 Shell 应用。
            continue;
        }
        let target = property(&details, &LINK_TARGET).or_else(|| file_path.clone());
        if let Some(target) = target.as_ref() {
            if non_app_uri(target) {
                continue;
            }
            if (file_path.is_some() || filesystem_name(target))
                && !filesystem_app_target(target, Path::new(target).is_file())
            {
                continue;
            }
        }
        if let Some(target) = target.filter(|target| extension(Path::new(target)) == "exe") {
            let args = property(&details, &LINK_ARGUMENTS).unwrap_or_default();
            let identity = desktop_identity(&target, &args, "");
            let launch_target = parsing_name
                .map(|parsing_name| LaunchTarget::Shell { parsing_name })
                .unwrap_or_else(|| LaunchTarget::File {
                    path: target.clone(),
                });
            let mut entry = CatalogEntry::new(name, "windows", target, launch_target, identity);
            entry.directory_unknown = true;
            entries.push(entry);
        } else if let Some(parsing_name) = parsing_name {
            // 无可靠路径的 Shell 应用不按显示名或猜测的 EXE 合并。
            let identity = format!("shell:{}", app_id.unwrap_or_else(|| parsing_name.clone()));
            entries.push(CatalogEntry::new(
                name,
                "windows",
                parsing_name.clone(),
                LaunchTarget::Shell { parsing_name },
                identity,
            ));
        }
    }
    Ok(entries)
}

fn is_packaged_id(id: &str) -> bool {
    id.split_once('!')
        .map(|(family, app)| {
            !app.is_empty()
                && family
                    .rsplit_once('_')
                    .map(|(_, publisher)| {
                        publisher.len() == 13
                            && publisher.chars().all(|c| c.is_ascii_alphanumeric())
                    })
                    .unwrap_or(false)
        })
        .unwrap_or(false)
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn filesystem_name(target: &str) -> bool {
    Path::new(target).is_absolute()
        || target.starts_with("\\\\")
        || (target.len() > 2
            && target.as_bytes()[1] == b':'
            && target.as_bytes()[0].is_ascii_alphabetic())
}

fn filesystem_app_target(target: &str, is_file: bool) -> bool {
    is_file && extension(Path::new(target)) == "exe"
}

fn non_app_uri(value: &str) -> bool {
    let Some((scheme, _)) = value.trim().split_once(':') else {
        return false;
    };
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto" | "file" | "ftp" | "ftps"
    )
}

fn wide_text(buffer: &[u16]) -> String {
    String::from_utf16_lossy(
        &buffer[..buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len())],
    )
}

fn file_entry(path: &Path, source: &str) -> Result<CatalogEntry, String> {
    if !path.is_file() {
        return Err("应用入口文件不存在".into());
    }
    let location = path.to_string_lossy().to_string();
    let details: IShellItem2 =
        unsafe { SHCreateItemFromParsingName(&HSTRING::from(location.as_str()), None) }
            .map_err(|error| format!("读取应用入口失败：{error}"))?;
    let item: IShellItem = details.cast().map_err(|error| error.to_string())?;
    let name = display_name(&item).unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    });
    match extension(path).as_str() {
        "exe" => Ok(CatalogEntry::new(
            name,
            source,
            location.clone(),
            LaunchTarget::File {
                path: location.clone(),
            },
            desktop_identity(&location, "", ""),
        )),
        "lnk" => {
            let link: IShellLinkW =
                unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
                    .map_err(|error| error.to_string())?;
            let persist: IPersistFile = link.cast().map_err(|error| error.to_string())?;
            unsafe { persist.Load(&HSTRING::from(location.as_str()), STGM_READ) }
                .map_err(|error| error.to_string())?;
            let arguments = match property(&details, &LINK_ARGUMENTS) {
                Some(arguments) => arguments,
                None => {
                    let mut buffer = vec![0u16; 65536];
                    unsafe { link.GetArguments(&mut buffer) }.map_err(|error| error.to_string())?;
                    wide_text(&buffer)
                }
            };
            let mut directory_buffer = vec![0u16; 32768];
            unsafe { link.GetWorkingDirectory(&mut directory_buffer) }
                .map_err(|error| error.to_string())?;
            let directory = wide_text(&directory_buffer);
            if let Some(aumid) = property(&details, &APP_ID).filter(|id| is_packaged_id(id)) {
                // 保留原 .lnk 作为启动目标，图标和启动参数遵循该入口。
                let identity = if arguments.is_empty() && directory.is_empty() {
                    packaged_identity(&aumid)
                } else {
                    format!(
                        "{}:{}",
                        packaged_identity(&aumid),
                        serde_json::to_string(&(arguments, directory))
                            .map_err(|error| error.to_string())?
                    )
                };
                let mut entry = CatalogEntry::new(
                    name,
                    source,
                    location.clone(),
                    LaunchTarget::File { path: location },
                    identity,
                );
                entry.kind = "packaged".into();
                return Ok(entry);
            }
            let mut target = property(&details, &LINK_TARGET).unwrap_or_default();
            if target.is_empty() {
                let mut buffer = vec![0u16; 32768];
                unsafe { link.GetPath(&mut buffer, std::ptr::null_mut(), 0) }
                    .map_err(|error| error.to_string())?;
                target = wide_text(&buffer);
            }
            if extension(Path::new(&target)) != "exe" {
                return Err("快捷方式目标不是可启动应用".into());
            }
            if !Path::new(&target).is_file() {
                return Err("快捷方式目标文件不存在".into());
            }
            let identity = desktop_identity(&target, &arguments, &directory);
            Ok(CatalogEntry::new(
                name,
                source,
                location.clone(),
                LaunchTarget::File { path: location },
                identity,
            ))
        }
        _ => Err("请选择 EXE 应用或 LNK 快捷方式".into()),
    }
}

pub(super) fn launch(target: &LaunchTarget) -> Result<(), String> {
    let target = target.clone();
    in_sta(move || match target {
        LaunchTarget::Packaged { aumid } => {
            let manager: IApplicationActivationManager = unsafe {
                CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)
            }
            .map_err(|error| format!("连接 Windows 应用激活服务失败：{error}"))?;
            unsafe { manager.ActivateApplication(&HSTRING::from(aumid), PCWSTR::null(), AO_NONE) }
                .map(|_| ())
                .map_err(|error| format!("启动 Windows 应用失败：{error}"))
        }
        LaunchTarget::File { path } => shell_launch(&path),
        LaunchTarget::Shell { parsing_name } => shell_launch(&parsing_name),
    })
}

fn shell_launch(path: &str) -> Result<(), String> {
    let file = HSTRING::from(path);
    let verb = HSTRING::from("open");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.map_err(|error| format!("启动应用失败：{error}"))
}

pub(super) fn icon(location: &str, size: u32) -> Result<String, String> {
    let location = location.to_string();
    in_sta(move || crate::shell::icon::extract_png_base64(&location, size))
}

pub(super) fn pick(owner: isize) -> Result<Option<CatalogEntry>, String> {
    in_sta(move || {
        let dialog: IFileOpenDialog =
            unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| error.to_string())?;
        let options = unsafe { dialog.GetOptions() }.map_err(|error| error.to_string())?;
        unsafe {
            dialog.SetOptions(
                options
                    | FOS_FORCEFILESYSTEM
                    | FOS_FILEMUSTEXIST
                    | FOS_PATHMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_NODEREFERENCELINKS,
            )
        }
        .map_err(|error| error.to_string())?;
        let title = HSTRING::from("添加应用或快捷方式");
        let label = HSTRING::from("应用和快捷方式 (*.exe; *.lnk)");
        let filter = HSTRING::from("*.exe;*.lnk");
        unsafe {
            dialog.SetTitle(&title).map_err(|error| error.to_string())?;
            dialog
                .SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: PCWSTR(label.as_ptr()),
                    pszSpec: PCWSTR(filter.as_ptr()),
                }])
                .map_err(|error| error.to_string())?;
        }
        if let Err(error) = unsafe { dialog.Show(Some(HWND(owner as *mut _))) } {
            if error.code().0 == 0x800704c7u32 as i32 {
                return Ok(None);
            }
            return Err(format!("打开应用选择框失败：{error}"));
        }
        let item = unsafe { dialog.GetResult() }.map_err(|error| error.to_string())?;
        let path = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
            .map(take_string)
            .map_err(|error| error.to_string())?;
        file_entry(Path::new(&path), "custom").map(Some)
    })
}

#[cfg(test)]
pub(super) fn test_file_entry(path: &Path) -> Result<CatalogEntry, String> {
    let path = path.to_path_buf();
    in_sta(move || file_entry(&path, "custom"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn packaged_identity_requires_a_package_family_shape() {
        assert!(super::is_packaged_id(
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
        assert!(!super::is_packaged_id("Chrome"));
        assert!(!super::is_packaged_id("custom!entry"));
    }

    #[test]
    fn known_filesystem_targets_require_an_existing_executable() {
        assert!(super::filesystem_app_target("C:\\Apps\\tool.EXE", true));
        assert!(!super::filesystem_app_target("C:\\Apps\\tool.exe", false));
        assert!(!super::filesystem_app_target("C:\\Apps\\Help.chm", true));
        assert!(!super::filesystem_app_target("C:\\Apps\\Manual.pdf", true));
        assert!(!super::filesystem_app_target("C:\\Apps\\Folder", false));
        assert!(!super::filesystem_name("shell:AppsFolder\\App"));
        assert!(!super::filesystem_name(
            "::{12345678-1234-1234-1234-123456789012}"
        ));
        assert!(super::filesystem_name("C:\\Apps\\Folder"));
    }

    #[test]
    fn help_urls_do_not_become_shell_application_entries() {
        for value in [
            "https://java.com/help",
            "HTTP://example.com",
            "mailto:help@example.com",
            "file:///C:/Apps/help.chm",
            "ftp://example.com/help",
        ] {
            assert!(super::non_app_uri(value), "{value}");
        }
        for value in [
            "shell:AppsFolder\\App",
            "ms-settings:display",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "::{12345678-1234-1234-1234-123456789012}",
            "C:\\Apps\\Tool.exe",
        ] {
            assert!(!super::non_app_uri(value), "{value}");
        }
    }

    #[test]
    fn windows_catalog_smoke_is_read_only() {
        let entries = super::collect().expect("Windows application collection");
        assert!(
            !entries.is_empty(),
            "expected installed Windows or Start Menu applications"
        );
        assert!(entries.iter().all(super::CatalogEntry::valid));
    }
}
