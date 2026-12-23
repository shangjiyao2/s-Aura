//! Shell 服务：专用 STA 线程承载全部 COM/Shell 操作（架构 §3.4/§3.5）。
//!
//! 桌面项枚举、图标提取、启动/重命名/删除、原生右键菜单都在此线程执行：
//! - Shell COM 接口偏好 STA；
//! - IContextMenu 的 TrackPopupMenu 需要本线程的隐藏 owner 窗口；
//! - Tauri command 线程只做请求转发，不直接触碰 COM。
//!
//! FIX-020（v1.1.2）：本线程必须持续泵 Windows 消息。右键菜单"复制"会把
//! 活在本 STA 的数据对象放上 OLE 剪贴板、DoDragDrop 结束后落点程序可能
//! 延迟读取数据——这些跨进程 COM 调用都经由本线程消息队列送达；此前
//! 阻塞式 `rx.recv()` 不取消息，导致微信/钉钉等粘贴/接收方永久挂起。
//! 现改为 PostMessage 唤醒 + 消息泵排空请求（与原生栅栏线程同款模式）。

pub(crate) mod drop_operation;
pub(crate) mod folder_drop;
mod enumerate;
mod desktop_positions;
pub(crate) mod icon;
pub(crate) mod image_proxy;
mod menu;
mod ops;
mod selection;
mod transfer;

pub mod dragout;

pub use enumerate::desktop_dirs;
pub use desktop_positions::DesktopSnapshot;
pub(crate) fn choose_archive_directory()->Option<String>{unsafe{windows::Win32::System::Ole::OleInitialize(None).ok()?;}let path=ops::pick_folder(None);unsafe{windows::Win32::System::Ole::OleUninitialize();}path}
use drop_operation::AsyncDropOperation;

use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostMessageW, TranslateMessage, MSG, WM_APP,
};

use crate::config::DesktopItem;

/// 唤醒 shell 线程排空请求队列（投递到隐藏 owner 窗口）。
const WM_SHELL_WAKE: u32 = WM_APP + 7;
static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);

fn wake_worker() {
    let h = WAKE_HWND.load(Ordering::Acquire);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(h as *mut _)),
                WM_SHELL_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub enum FolderImportCompletion {
    Reply(Sender<Result<(), String>>),
    Async(AsyncDropOperation),
}

pub enum ShellRequest {
    DesktopSnapshot { reply: Sender<Result<DesktopSnapshot, String>> },
    PositionDesktopItems { positions: Vec<(String, i32, i32)>, reply: Sender<Result<(), String>> },
    ListItems {
        include_virtual: bool,
        extra_virtual: Vec<String>,
        reply: Sender<Vec<DesktopItem>>,
    },
    GetIcon {
        id: String,
        size: u32,
        reply: Sender<Result<String, String>>,
    },
    Launch {
        id: String,
        reply: Sender<Result<(), String>>,
    },
    Rename {
        id: String,
        new_name: String,
        reply: Sender<Result<String, String>>,
    },
    Delete {
        ids: Vec<String>,
        reply: Sender<Result<(), String>>,
    },
    /// 弹出原生右键菜单（fire-and-forget：菜单是模态的，不回发结果）。
    ContextMenu { ids: Vec<String>, x: i32, y: i32 },
    /// 原生渲染用：提取预乘 BGRA 像素（T7-1）。
    GetIconRaw {
        id: String,
        size: u32,
        reply: Sender<Result<(u32, u32, Vec<u8>), String>>,
    },
    /// 发起系统级 OLE 拖出（仅 WebView 回退层使用；原生层在栅栏 UI 线程
    /// 直接调用 dragout::drag_out_inline，见 FIX-022）。
    DragOut { ids: Vec<String> },
    /// Ctrl+C：所选项以复制语义放上剪贴板（fire-and-forget）。
    CopyToClipboard { ids: Vec<String> },
    /// 外部文件导入桌面，返回实际成功路径；copy 是已经协商的语义。
    ImportFiles {
        paths: Vec<String>,
        copy: bool,
        reply: Sender<Result<Vec<String>, String>>,
    },
    /// v1.2 传送门枚举：目标文件夹顶层（截前 500，带截断前总数）；
    /// 结果经 NativeEvent::PortalLoaded 回投（不阻塞栅栏 UI 线程），epoch 供丢弃陈旧结果。
    PortalItems {
        fence_id: String,
        epoch: u64,
        path: String,
        sort: String,
    },
    /// 传送门导入：必须同步完成或经 AsyncCapability 确认，不能丢弃完成责任。
    /// force_copy：修饰键强制语义（Ctrl 复制/Shift 移动），None=按卷判定。
    ImportToFolder {
        paths: Vec<String>,
        dest: String,
        force_copy: Option<bool>,
        completion: FolderImportCompletion,
    },
    /// v1.2 系统文件夹选择框（模态，结果经 NativeEvent::FolderPicked 回投，
    /// 不阻塞栅栏 UI 线程）。
    PickFolder { purpose: crate::native::PickPurpose },
}

/// Shell 服务句柄（tauri manage）。
#[derive(Clone)]
pub struct ShellHandle {
    tx: Sender<ShellRequest>,
}

impl ShellHandle {
    pub fn desktop_snapshot(&self) -> Result<DesktopSnapshot, String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::DesktopSnapshot { reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    /// 只有用户手动拖动自由桌面图标时调用。
    pub fn position_desktop_items(&self, positions: Vec<(String, i32, i32)>) -> Result<(), String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::PositionDesktopItems { positions, reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    /// 入队并唤醒工作线程（FIX-020：工作线程在消息泵中等待，不再阻塞 recv）。
    fn post(&self, req: ShellRequest) -> Result<(), String> {
        self.tx.send(req).map_err(|_| "shell worker gone".to_string())?;
        wake_worker();
        Ok(())
    }

    pub fn list_items(&self, include_virtual: bool) -> Vec<DesktopItem> {
        self.list_items_with_virtual(include_virtual, &[])
    }

    /// 保留用户已手动归栏的其他命名空间图标，不依赖桌面视图位置查询成功。
    pub fn list_items_with_virtual(&self, include_virtual: bool, extra_virtual: &[String]) -> Vec<DesktopItem> {
        self.list_items_with_virtual_checked(include_virtual, extra_virtual).unwrap_or_default()
    }

    pub fn list_items_checked(&self, include_virtual: bool) -> Result<Vec<DesktopItem>, String> {
        self.list_items_with_virtual_checked(include_virtual, &[])
    }

    pub fn list_items_with_virtual_checked(&self, include_virtual: bool, extra_virtual: &[String]) -> Result<Vec<DesktopItem>, String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::ListItems { include_virtual, extra_virtual: extra_virtual.to_vec(), reply })?;
        rx.recv_timeout(std::time::Duration::from_secs(5)).map_err(|e|format!("desktop snapshot unavailable: {e}"))
    }

    pub fn get_icon(&self, id: String, size: u32) -> Result<String, String> {
        // 图像代理不能占用文件操作和上下文菜单的 STA 请求队列。
        icon::extract_png_base64(&id,size)
    }

    pub fn get_icon_raw(&self, id: String, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
        image_proxy::extract_raw(&id,size)
    }

    pub fn launch(&self, id: String) -> Result<(), String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::Launch { id, reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    pub fn rename(&self, id: String, new_name: String) -> Result<String, String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::Rename { id, new_name, reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    pub fn delete(&self, ids: Vec<String>) -> Result<(), String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::Delete { ids, reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    pub fn context_menu(&self, ids: Vec<String>, x: i32, y: i32) {
        let _ = self.post(ShellRequest::ContextMenu { ids, x, y });
    }

    pub fn drag_out(&self, ids: Vec<String>) {
        let _ = self.post(ShellRequest::DragOut { ids });
    }

    /// Ctrl+C 复制到剪贴板（fire-and-forget，失败仅记日志）。
    pub fn copy_clipboard(&self, ids: Vec<String>) {
        let _ = self.post(ShellRequest::CopyToClipboard { ids });
    }

    pub fn import_files(&self, paths: Vec<String>) -> Result<Vec<String>, String> {
        self.import_desktop_drop(paths, false)
    }

    pub fn import_desktop_drop(&self, paths: Vec<String>, copy: bool) -> Result<Vec<String>, String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::ImportFiles { paths, copy, reply })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    /// v1.2 传送门枚举（fire-and-forget，结果回投 NativeEvent::PortalLoaded）。
    pub fn portal_items_async(&self, fence_id: String, epoch: u64, path: String, sort: String) {
        let _ = self.post(ShellRequest::PortalItems { fence_id, epoch, path, sort });
    }

    /// 不支持异步协议的拖放源必须等待真实完成，不能入队后就宣称 MOVE 成功。
    pub fn import_folder_checked(&self, paths: Vec<String>, dest: String, copy: bool) -> Result<(), String> {
        let (reply, rx) = channel();
        self.post(ShellRequest::ImportToFolder {
            paths, dest, force_copy: Some(copy), completion: FolderImportCompletion::Reply(reply),
        })?;
        rx.recv().map_err(|_| "shell worker gone")?
    }

    pub fn import_folder_async(&self, paths: Vec<String>, dest: String, operation: AsyncDropOperation) -> Result<(), String> {
        let copy = operation.is_copy();
        self.post(ShellRequest::ImportToFolder {
            paths, dest, force_copy: Some(copy), completion: FolderImportCompletion::Async(operation),
        })
    }

    /// v1.2 两路径是否同卷（拖放效果指示用，纯 Win32 调用可在任意线程执行）。
    pub fn same_volume(a: &str, b: &str) -> bool {
        ops::same_volume(a, b)
    }

    /// v1.2 弹出文件夹选择框（fire-and-forget，结果回投原生事件）。
    pub fn pick_folder(&self, purpose: crate::native::PickPurpose) {
        let _ = self.post(ShellRequest::PickFolder { purpose });
    }
}

/// 启动 shell 工作线程，返回请求句柄。
pub fn start() -> ShellHandle {
    let (tx, rx) = channel::<ShellRequest>();
    std::thread::Builder::new()
        .name("saura-shell".into())
        .spawn(move || worker(rx))
        .expect("spawn shell worker");
    ShellHandle { tx }
}

fn worker(rx: Receiver<ShellRequest>) {
    unsafe {
        // OLE 初始化（含 STA COM）：DoDragDrop / 剪贴板拖拽语义必需
        let _ = OleInitialize(None);
    }
    let owner = menu::create_owner_window();
    WAKE_HWND.store(owner, Ordering::Release);
    let mut icon_cache: HashMap<(String, u32), String> = HashMap::new();

    // 先排空窗口就绪前已入队的请求（此时唤醒消息可能尚未投递）
    if !drain(&rx, owner, &mut icon_cache) {
        return;
    }
    // 审计 FIX-020 #1：自投一次唤醒，闭合"客户端读到旧 WAKE_HWND=0 跳过唤醒、
    // 而上面 drain 恰已判空"的启动瞬间 store→load 竞态（进泵后必再排空一轮）
    wake_worker();

    // 消息泵（FIX-020）：既响应唤醒排空请求，也让本 STA 能接收
    // 跨进程 COM 回调（剪贴板数据对象 GetData 等）。
    // 模态期（TrackPopupMenu 自带泵）唤醒消息被派发到
    // owner 窗口后丢弃，但 drain 在每个请求完成后继续 try_recv，不丢请求。
    unsafe {
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 == 0 {
                break;
            }
            if r.0 == -1 {
                // 防御（FIX-021）：错误态不可进入忙转
                tracing::warn!("shell GetMessageW returned -1");
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }
            // 校验目标窗口：避免误吞第三方 shell 扩展窗口的同号消息（审计 #2）
            if msg.message == WM_SHELL_WAKE && msg.hwnd.0 as isize == owner {
                if !drain(&rx, owner, &mut icon_cache) {
                    break;
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// 排空请求队列。返回 false 表示所有发送端已关闭（应用退出）。
fn drain(
    rx: &Receiver<ShellRequest>,
    owner: isize,
    icon_cache: &mut HashMap<(String, u32), String>,
) -> bool {
    loop {
        match rx.try_recv() {
            Ok(req) => handle(req, owner, icon_cache),
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => return false,
        }
    }
}

fn kind_of(req: &ShellRequest) -> &'static str {
    match req {
        ShellRequest::DesktopSnapshot { .. } => "desktop_snapshot",
        ShellRequest::PositionDesktopItems { .. } => "position_desktop_items",
        ShellRequest::ListItems { .. } => "list_items",
        ShellRequest::GetIcon { .. } => "get_icon",
        ShellRequest::Launch { .. } => "launch",
        ShellRequest::Rename { .. } => "rename",
        ShellRequest::Delete { .. } => "delete",
        ShellRequest::ContextMenu { .. } => "context_menu",
        ShellRequest::GetIconRaw { .. } => "get_icon_raw",
        ShellRequest::DragOut { .. } => "drag_out",
        ShellRequest::CopyToClipboard { .. } => "copy_clipboard",
        ShellRequest::ImportFiles { .. } => "import_files",
        ShellRequest::PortalItems { .. } => "portal_items",
        ShellRequest::ImportToFolder { .. } => "import_to_folder",
        ShellRequest::PickFolder { .. } => "pick_folder",
    }
}

fn handle(
    req: ShellRequest,
    owner: isize,
    icon_cache: &mut HashMap<(String, u32), String>,
) {
    // FIX-021 插桩：卡死时日志最后一行即元凶请求；慢请求告警
    let kind = kind_of(&req);
    let t0 = std::time::Instant::now();
    dispatch(req, owner, icon_cache);
    let ms = t0.elapsed().as_millis();
    if ms > 3000 {
        tracing::warn!(kind, ms, "slow shell request");
    } else {
        tracing::debug!(kind, ms, "shell request done");
    }
}

fn dispatch(
    req: ShellRequest,
    owner: isize,
    icon_cache: &mut HashMap<(String, u32), String>,
) {
    match req {
        ShellRequest::DesktopSnapshot { reply } => {
            let _ = reply.send(desktop_positions::snapshot());
        }
        ShellRequest::PositionDesktopItems { positions, reply } => {
            let _ = reply.send(desktop_positions::position_items(&positions));
        }
        ShellRequest::ListItems { include_virtual, extra_virtual, reply } => {
            let mut items = enumerate::desktop_items(include_virtual);
            for id in extra_virtual.iter().filter(|id| id.starts_with("::{")) {
                if !include_virtual && enumerate::VIRTUAL_ITEMS.iter().any(|known| known.eq_ignore_ascii_case(id)) { continue; }
                if !items.iter().any(|item| item.id.eq_ignore_ascii_case(id)) {
                    if let Some(item) = enumerate::virtual_item(id) { items.push(item); }
                }
            }
            let _ = reply.send(items);
        }
        ShellRequest::GetIcon { id, size, reply } => {
            use std::os::windows::fs::MetadataExt;
            let version=std::fs::metadata(&id).map(|meta|format!("{}:{}:{}:{}",meta.creation_time(),meta.last_write_time(),meta.file_size(),meta.file_attributes())).unwrap_or_default();
            let key = (format!("{id}|{version}"), size);
            let result = if let Some(hit) = icon_cache.get(&key) {
                Ok(hit.clone())
            } else {
                let r = icon::extract_png_base64(&id, size);
                if let Ok(ref data) = r {
                    // 回退页面的 PNG 缓存也有硬预算，不能随路径无限增长。
                    while icon_cache.len() >= 256 || icon_cache.values().map(String::len).sum::<usize>() + data.len() > 16 * 1024 * 1024 {
                        let Some(oldest) = icon_cache.keys().next().cloned() else { break };
                        icon_cache.remove(&oldest);
                    }
                    icon_cache.insert(key, data.clone());
                }
                r
            };
            let _ = reply.send(result);
        }
        ShellRequest::Launch { id, reply } => {
            let _ = reply.send(ops::launch(&id));
        }
        ShellRequest::Rename { id, new_name, reply } => {
            let _ = reply.send(ops::rename(&id, &new_name));
        }
        ShellRequest::Delete { ids, reply } => {
            let _ = reply.send(ops::delete_to_recycle_bin(&ids));
        }
        ShellRequest::ContextMenu { ids, x, y } => {
            tracing::info!(count = ids.len(), x, y, "context menu open");
            if let Err(e) = menu::show_native_menu(owner, &ids, x, y) {
                tracing::warn!(error = %e, "context menu failed");
            }
        }
        ShellRequest::GetIconRaw { id, size, reply } => {
            let _ = reply.send(icon::extract_raw_premultiplied(&id, size));
        }
        ShellRequest::DragOut { ids } => {
            // WebView 回退层专用（原生层不走此路径，见 FIX-022）
            dragout::drag_out_inline(&ids);
        }
        ShellRequest::CopyToClipboard { ids } => {
            tracing::info!(count = ids.len(), "copy to clipboard");
            if let Err(e) = dragout::copy_to_clipboard(&ids) {
                tracing::warn!(error = %e, "copy to clipboard failed");
            }
        }
        ShellRequest::ImportFiles { paths, copy, reply } => {
            let _ = reply.send(ops::import_to_desktop(&paths, copy));
        }
        ShellRequest::PortalItems { fence_id, epoch, path, sort } => {
            let items = enumerate::portal_items(std::path::Path::new(&path), &sort);
            crate::native::notify(crate::native::NativeEvent::PortalLoaded {
                fence_id,
                epoch,
                items,
            });
        }
        ShellRequest::ImportToFolder { paths, dest, force_copy, completion } => {
            match completion {
                FolderImportCompletion::Async(operation) => {
                    if let Err(error) = operation.run(|| ops::import_to_folder(&paths, &dest, force_copy)) {
                        tracing::warn!(%error, %dest, "async import to folder failed");
                    }
                }
                FolderImportCompletion::Reply(reply) => {
                    let _ = reply.send(ops::import_to_folder(&paths, &dest, force_copy));
                }
            }
        }
        ShellRequest::PickFolder { purpose } => {
            // 对话框可长时间开着：独立短命 STA 线程模态运行，
            // 不占 shell 工作线程（审计 v1.2 P2-8）
            let spawned = std::thread::Builder::new()
                .name("saura-pick-folder".into())
                .spawn(move || {
                    use windows::Win32::System::Com::{
                        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
                    };
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    let path = ops::pick_folder(None);
                    crate::native::notify(crate::native::NativeEvent::FolderPicked {
                        purpose,
                        path,
                    });
                    unsafe {
                        CoUninitialize();
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "spawn pick-folder thread failed");
            }
        }
    }
}
