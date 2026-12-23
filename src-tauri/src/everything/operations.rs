//! 文件操作只接收后端结果表解析出的路径，不接受 UI 自由指定路径。

use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetOpenClipboardWindow, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    ILFindLastID, SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindowThreadProcessId, HWND_MESSAGE, SW_SHOWNORMAL,
    WINDOW_EX_STYLE, WINDOW_STYLE,
};

const CLIPBOARD_OPEN_ATTEMPTS: usize = 10;
const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(50);

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

fn sta<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    std::thread::Builder::new()
        .name("search-file-shell".into())
        .spawn(move || {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
                .map_err(|error| error.to_string())?;
            let _apartment = Apartment;
            work()
        })
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "文件操作线程异常".to_string())?
}

pub(super) fn open(path: &str) -> Result<(), String> {
    let path = path.to_string();
    sta(move || {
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
        unsafe { ShellExecuteExW(&mut info) }.map_err(|error| format!("打开文件失败：{error}"))
    })
}

struct Pidl(*mut ITEMIDLIST);
impl Pidl {
    fn parse(path: &str) -> Result<Self, String> {
        let mut raw = std::ptr::null_mut();
        let result = unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut raw, 0, None) };
        let pidl = Self(raw);
        result.map_err(|error| format!("解析文件位置失败：{error}"))?;
        if pidl.0.is_null() {
            return Err("文件位置不存在".into());
        }
        Ok(pidl)
    }
}
impl Drop for Pidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0 as *const _));
            }
        }
    }
}

pub(super) fn reveal(path: &str, parent: &str) -> Result<(), String> {
    let (path, parent) = (path.to_string(), parent.to_string());
    sta(move || {
        let folder = Pidl::parse(&parent)?;
        if parent == path {
            return unsafe { SHOpenFolderAndSelectItems(folder.0, None, 0) }
                .map_err(|error| error.to_string());
        }
        let item = Pidl::parse(&path)?;
        let child = unsafe { ILFindLastID(item.0) };
        if child.is_null() {
            return Err("无法定位搜索结果".into());
        }
        unsafe { SHOpenFolderAndSelectItems(folder.0, Some(&[child]), 0) }
            .map_err(|error| format!("定位文件失败：{error}"))
    })
}

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

struct ClipboardOwner(HWND);
impl ClipboardOwner {
    fn create() -> Result<Self, String> {
        // STATIC 是系统内置窗口类；当前 STA 拥有隐藏窗口，不依赖 WebView 的生命周期。
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("s-Aura file search clipboard"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .map(Self)
        .map_err(|error| format!("创建剪贴板宿主失败：{error}"))
    }
}
impl Drop for ClipboardOwner {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn retry_clipboard_open<E>(
    mut open: impl FnMut() -> Result<(), E>,
    mut pause: impl FnMut(),
) -> Result<(), E> {
    for attempt in 0..CLIPBOARD_OPEN_ATTEMPTS {
        match open() {
            Ok(()) => return Ok(()),
            Err(error) if attempt + 1 == CLIPBOARD_OPEN_ATTEMPTS => return Err(error),
            Err(_) => pause(),
        }
    }
    unreachable!("clipboard retry count is positive")
}

fn clipboard_open_failed(
    error: windows::core::Error,
    requested_owner: isize,
    owner: HWND,
) -> String {
    // 只记录占用者句柄/进程，绝不读取剪贴板内容；NULL 也可能表示未关联窗口的占用。
    let holder = unsafe { GetOpenClipboardWindow() }.unwrap_or_default();
    let mut process_id = 0;
    if !holder.0.is_null() {
        unsafe {
            GetWindowThreadProcessId(holder, Some(&mut process_id));
        }
    }
    tracing::debug!(holder_hwnd = holder.0 as isize, holder_process_id = process_id,
        clipboard_owner_hwnd = owner.0 as isize, requested_owner_hwnd = requested_owner,
        attempts = CLIPBOARD_OPEN_ATTEMPTS, %error, "clipboard open failed after bounded retries");
    format!("剪贴板正被占用：{error}")
}
struct Memory(Option<HGLOBAL>);
impl Drop for Memory {
    fn drop(&mut self) {
        if let Some(memory) = self.0.take() {
            let _ = unsafe { GlobalFree(Some(memory)) };
        }
    }
}

pub(super) fn copy_path(path: &str, owner: isize) -> Result<(), String> {
    let path = path.to_string();
    sta(move || {
        let text: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut memory = Memory(Some(
            unsafe { GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) }
                .map_err(|error| error.to_string())?,
        ));
        let allocation = memory.0.unwrap();
        let pointer = unsafe { GlobalLock(allocation) };
        if pointer.is_null() {
            return Err("无法分配剪贴板内容".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), pointer.cast::<u16>(), text.len());
            let _ = GlobalUnlock(allocation);
        }
        let clipboard_owner = ClipboardOwner::create()?;
        retry_clipboard_open(
            || unsafe { OpenClipboard(Some(clipboard_owner.0)) },
            || std::thread::sleep(CLIPBOARD_RETRY_DELAY),
        )
        .map_err(|error| clipboard_open_failed(error, owner, clipboard_owner.0))?;
        // 声明顺序保证 CloseClipboard 先于宿主窗口销毁，只有成功打开后才关闭。
        let _clipboard = Clipboard;
        unsafe { EmptyClipboard() }.map_err(|error| error.to_string())?;
        // CF_UNICODETEXT = 13；成功后 HGLOBAL 所有权转移给系统。
        unsafe { SetClipboardData(13, Some(HANDLE(allocation.0))) }
            .map_err(|error| format!("复制文件路径失败：{error}"))?;
        memory.0 = None;
        Ok(())
    })
}

pub(super) fn icon(path: &str, size: u32) -> Result<String, String> {
    let path = path.to_string();
    sta(move || crate::shell::icon::extract_png_base64(&path, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_busy_retries_until_success_without_an_extra_pause() {
        let mut attempts = 0;
        let mut pauses = 0;
        let result = retry_clipboard_open(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(attempts)
                } else {
                    Ok(())
                }
            },
            || pauses += 1,
        );
        assert!(result.is_ok());
        assert_eq!((attempts, pauses), (3, 2));
    }

    #[test]
    fn persistent_failure_returns_the_final_original_error_with_a_bound() {
        let mut attempts = 0;
        let mut pauses = 0;
        let result = retry_clipboard_open(
            || {
                attempts += 1;
                Err(attempts)
            },
            || pauses += 1,
        );
        assert_eq!(result.unwrap_err(), CLIPBOARD_OPEN_ATTEMPTS);
        assert_eq!(
            (attempts, pauses),
            (CLIPBOARD_OPEN_ATTEMPTS, CLIPBOARD_OPEN_ATTEMPTS - 1)
        );
        let mut no_pause = 0;
        assert!(retry_clipboard_open(|| Ok::<(), ()>(()), || no_pause += 1).is_ok());
        assert_eq!(no_pause, 0);
    }
}
