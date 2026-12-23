//! Everything Windows IPC；二进制布局依据官方 Everything IPC 头文件。

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, RegisterClassW, SendMessageTimeoutW,
    TranslateMessage, UnregisterClassW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE,
    QS_ALLINPUT, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
    WM_COPYDATA, WM_QUIT, WM_USER, WNDCLASSW,
};

use super::{protocol, EverythingStatus, FileSearchRequest};

const SEND_TIMEOUT_MS: u32 = 350;
const REPLY_TIMEOUT: Duration = Duration::from_millis(2500);
const CALL_TIMEOUT: Duration = Duration::from_secs(8);
const PENDING_LIMIT: usize = 16;
const DRAIN_LIMIT: usize = 32;
const REPLACED: &str = "搜索已被新的请求替代";
const WAKE_MESSAGE: u32 = WM_APP + 92;

#[derive(Debug)]
pub(super) struct RawFile {
    pub path: String,
    pub kind: String,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Debug)]
pub(super) struct RawPage {
    pub items: Vec<RawFile>,
    pub total: u32,
    pub offset: u32,
    pub sort_applied: bool,
}

enum Command {
    Status(mpsc::Sender<Result<EverythingStatus, String>>),
    Search(FileSearchRequest, mpsc::Sender<Result<RawPage, String>>),
}

impl Command {
    fn reject(self, error: &str) {
        match self {
            Self::Status(reply) => {
                let _ = reply.send(Err(error.into()));
            }
            Self::Search(_, reply) => {
                let _ = reply.send(Err(error.into()));
            }
        }
    }
}

pub(super) struct Worker {
    sender: Option<mpsc::SyncSender<Command>>,
    stopped: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    reply_hwnd: Arc<AtomicIsize>,
}

impl Worker {
    pub fn start() -> Self {
        let (sender, receiver) = mpsc::sync_channel(8);
        let stopped = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let reply_hwnd = Arc::new(AtomicIsize::new(0));
        let (thread_stopped, thread_error) = (stopped.clone(), error.clone());
        let thread_hwnd = reply_hwnd.clone();
        let spawned = std::thread::Builder::new()
            .name("everything-ipc".into())
            .spawn(move || {
                if let Err(failure) = run(receiver, &thread_stopped, &thread_hwnd) {
                    *thread_error.lock() = Some(failure);
                }
            });
        let sender = match spawned {
            Ok(_) => Some(sender),
            Err(failure) => {
                *error.lock() = Some(failure.to_string());
                None
            }
        };
        Self {
            sender,
            stopped,
            error,
            reply_hwnd,
        }
    }

    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        wake(&self.reply_hwnd);
    }

    fn send(&self, command: Command) -> Result<(), String> {
        if self.stopped.load(Ordering::Acquire) {
            return Err("Everything 搜索线程已关闭".into());
        }
        self.sender
            .as_ref()
            .ok_or_else(|| {
                self.error
                    .lock()
                    .clone()
                    .unwrap_or_else(|| "无法启动 Everything 搜索线程".into())
            })?
            .try_send(command)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "搜索请求过多，请稍后重试".into(),
                mpsc::TrySendError::Disconnected(_) => self
                    .error
                    .lock()
                    .clone()
                    .unwrap_or_else(|| "Everything 搜索线程已停止".into()),
            })?;
        // 发布 HWND 前入队的请求由启动时的 try_recv 排空；之后通过消息唤醒。
        wake(&self.reply_hwnd);
        Ok(())
    }

    pub fn status(&self) -> Result<EverythingStatus, String> {
        let (reply, response) = mpsc::channel();
        self.send(Command::Status(reply))?;
        response
            .recv_timeout(CALL_TIMEOUT)
            .map_err(|_| "读取 Everything 状态超时".to_string())?
    }

    pub fn search(&self, request: FileSearchRequest) -> Result<RawPage, String> {
        let (reply, response) = mpsc::channel();
        self.send(Command::Search(request, reply))?;
        response
            .recv_timeout(CALL_TIMEOUT)
            .map_err(|_| "Everything 搜索未能及时完成".to_string())?
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn wake(published: &AtomicIsize) -> bool {
    let value = published.load(Ordering::Acquire);
    if value == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(value as *mut _)),
            WAKE_MESSAGE,
            WPARAM(0),
            LPARAM(0),
        )
    }
    .is_ok()
}

#[derive(Default)]
struct Inbox {
    active: Option<u32>,
    payload: Option<Result<Vec<u8>, String>>,
}
thread_local! { static INBOX: RefCell<Inbox> = RefCell::new(Inbox::default()); }

unsafe extern "system" fn reply_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WAKE_MESSAGE {
        return LRESULT(0);
    }
    if message == WM_COPYDATA && lparam.0 != 0 {
        // Windows 仅在本次 WM_COPYDATA 回调内保证消息内存有效，必须先复制再退出。
        let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).read_unaligned() };
        return INBOX.with(|cell| {
            let mut inbox = cell.borrow_mut();
            if inbox.active.map(|id| id as usize) != Some(data.dwData) || inbox.payload.is_some() {
                return LRESULT(0);
            }
            let length = data.cbData as usize;
            inbox.payload = Some(
                if data.lpData.is_null() || length < 20 || length > protocol::MAX_BUFFER_BYTES {
                    Err("Everything 返回了无效的 IPC 消息大小".into())
                } else {
                    Ok(
                        unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), length) }
                            .to_vec(),
                    )
                },
            );
            LRESULT(1)
        });
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

struct ReplyWindow {
    hwnd: HWND,
    class: HSTRING,
    instance: HINSTANCE,
    published: Arc<AtomicIsize>,
}
impl ReplyWindow {
    fn create(published: Arc<AtomicIsize>) -> Result<Self, String> {
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map_err(|error| error.to_string())?
            .into();
        let class = HSTRING::from(format!("sAuraEverythingReply-{}", uuid::Uuid::new_v4()));
        let definition = WNDCLASSW {
            lpfnWndProc: Some(reply_proc),
            hInstance: instance,
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&definition) } == 0 {
            return Err("无法注册 Everything 回复窗口".into());
        }
        let created = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                &class,
                w!("s-Aura Everything IPC"),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
        };
        match created {
            Ok(hwnd) => {
                published.store(hwnd.0 as isize, Ordering::Release);
                Ok(Self {
                    hwnd,
                    class,
                    instance,
                    published,
                })
            }
            Err(error) => {
                let _ = unsafe { UnregisterClassW(&class, Some(instance)) };
                Err(format!("无法创建 Everything 回复窗口：{error}"))
            }
        }
    }
}
impl Drop for ReplyWindow {
    fn drop(&mut self) {
        self.published.store(0, Ordering::Release);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(&self.class, Some(self.instance));
        }
    }
}

struct ActiveReply;
impl Drop for ActiveReply {
    fn drop(&mut self) {
        INBOX.with(|cell| *cell.borrow_mut() = Inbox::default());
    }
}

fn pump() -> bool {
    let mut message = MSG::default();
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        if message.message == WM_QUIT {
            return false;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    true
}

fn run(
    receiver: mpsc::Receiver<Command>,
    stopped: &AtomicBool,
    published: &Arc<AtomicIsize>,
) -> Result<(), String> {
    let window = ReplyWindow::create(published.clone())?;
    // 关闭 HWND 发布前入队且尚未发出唤醒的启动竞态。
    wake(published);
    let mut pending = VecDeque::new();
    let mut next_reply_id = 1u32;
    while !stopped.load(Ordering::Acquire) {
        let command = match pending.pop_front() {
            Some(command) => command,
            None => match receiver.try_recv() {
                Ok(command) => command,
                Err(mpsc::TryRecvError::Empty) => {
                    // GetMessage 在无请求时休眠；入队与退出均由 WAKE_MESSAGE 唤醒。
                    let mut message = MSG::default();
                    let result = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
                    if result == -1 {
                        return Err("Everything 回复窗口消息循环失败".into());
                    }
                    if result == 0 {
                        break;
                    }
                    unsafe {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
            },
        };
        let command = coalesce(command, &mut pending, &receiver);
        match command {
            Command::Status(reply) => {
                let _ = reply.send(status());
            }
            Command::Search(request, reply) => {
                let id = next_reply_id;
                next_reply_id = next_reply_id
                    .checked_add(1)
                    .ok_or("Everything 回复序号已耗尽，请重启应用")?;
                let result = search(window.hwnd, id, &request, &receiver, &mut pending, stopped);
                let _ = reply.send(result);
            }
        }
    }
    for command in pending {
        command.reject("Everything 搜索线程已关闭");
    }
    Ok(())
}

fn coalesce(
    mut command: Command,
    pending: &mut VecDeque<Command>,
    receiver: &mpsc::Receiver<Command>,
) -> Command {
    for _ in 0..DRAIN_LIMIT {
        let Ok(next) = receiver.try_recv() else { break };
        if pending.len() >= PENDING_LIMIT {
            next.reject("搜索请求过多，请稍后重试");
        } else {
            pending.push_back(next);
        }
    }
    if matches!(command, Command::Search(_, _)) {
        let mut retained = VecDeque::new();
        while let Some(next) = pending.pop_front() {
            if matches!((&command, &next), (Command::Search(current, _), Command::Search(incoming, _))
                if current.category == incoming.category)
            {
                command.reject(REPLACED);
                command = next;
            } else {
                retained.push_back(next);
            }
        }
        *pending = retained;
    }
    command
}

fn server_window() -> Result<HWND, String> {
    unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), PCWSTR::null()) }
        .map_err(|_| "未找到运行中的 Everything，请先打开 Everything".into())
}

fn send(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Result<usize, String> {
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            SEND_TIMEOUT_MS,
            Some(&mut result),
        )
    };
    if sent.0 == 0 {
        Err("Everything 未响应，可能正在建立索引或权限级别不同".into())
    } else {
        Ok(result)
    }
}

fn status() -> Result<EverythingStatus, String> {
    let hwnd = server_window()?;
    let mut version = Vec::new();
    for index in 0..4 {
        version.push(send(hwnd, WM_USER, WPARAM(index), LPARAM(0))?);
    }
    let version_text = version
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".");
    if (version[0], version[1], version[2]) < (1, 4, 1) {
        return Ok(EverythingStatus {
            available: false,
            version: Some(version_text),
            error: Some("需要 Everything 1.4.1 或更新版本".into()),
        });
    }
    if send(hwnd, WM_USER, WPARAM(401), LPARAM(0))? == 0 {
        return Ok(EverythingStatus {
            available: false,
            version: Some(version_text),
            error: Some("Everything 正在建立索引，请稍后重试".into()),
        });
    }
    Ok(EverythingStatus {
        available: true,
        version: Some(version_text),
        error: None,
    })
}

fn search(
    hwnd: HWND,
    reply_id: u32,
    request: &FileSearchRequest,
    receiver: &mpsc::Receiver<Command>,
    pending: &mut VecDeque<Command>,
    stopped: &AtomicBool,
) -> Result<RawPage, String> {
    let bytes = protocol::query_bytes(request, hwnd.0 as usize as u32, reply_id)?;
    let server = server_window()?;
    INBOX.with(|cell| {
        *cell.borrow_mut() = Inbox {
            active: Some(reply_id),
            payload: None,
        }
    });
    let _active = ActiveReply;
    let data = COPYDATASTRUCT {
        dwData: protocol::QUERY2_W,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    let accepted = send(
        server,
        WM_COPYDATA,
        WPARAM(hwnd.0 as usize),
        LPARAM((&data as *const COPYDATASTRUCT) as isize),
    )?;
    if accepted == 0 && !INBOX.with(|cell| cell.borrow().payload.is_some()) {
        return Err("Everything 未接受查询，请确认 1.4.1 或更新版本正在运行".into());
    }
    let deadline = Instant::now() + REPLY_TIMEOUT;
    loop {
        if stopped.load(Ordering::Acquire) || !pump() {
            return Err("Everything 搜索已关闭".into());
        }
        if let Some(payload) = INBOX.with(|cell| cell.borrow_mut().payload.take()) {
            return protocol::parse_reply(&payload?, request);
        }
        let mut superseded = false;
        for _ in 0..DRAIN_LIMIT {
            let Ok(next) = receiver.try_recv() else { break };
            if pending.len() >= PENDING_LIMIT {
                next.reject("搜索请求过多，请稍后重试");
                continue;
            }
            superseded |= same_category_search(&next, request);
            pending.push_back(next);
        }
        if superseded {
            return Err(REPLACED.into());
        }
        if Instant::now() >= deadline {
            return Err("Everything 返回搜索结果超时，请稍后重试".into());
        }
        unsafe {
            MsgWaitForMultipleObjectsEx(None, 25, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

fn same_category_search(command: &Command, active: &FileSearchRequest) -> bool {
    matches!(command, Command::Search(incoming, _) if incoming.category == active.category)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_copies_owned_bytes_and_ignores_late_or_duplicate_ids() {
        INBOX.with(|cell| {
            *cell.borrow_mut() = Inbox {
                active: Some(73),
                payload: None,
            }
        });
        let _active = ActiveReply;
        let mut bytes = vec![9u8; 20];
        let mut data = COPYDATASTRUCT {
            dwData: 72,
            cbData: 20,
            lpData: bytes.as_mut_ptr().cast(),
        };
        let callback = |data: &COPYDATASTRUCT| unsafe {
            reply_proc(
                HWND::default(),
                WM_COPYDATA,
                WPARAM(0),
                LPARAM((data as *const COPYDATASTRUCT) as isize),
            )
        };
        assert_eq!(callback(&data).0, 0);
        assert!(INBOX.with(|cell| cell.borrow().payload.is_none()));
        data.dwData = 73;
        assert_eq!(callback(&data).0, 1);
        bytes[0] = 1;
        assert_eq!(callback(&data).0, 0);
        let copied = INBOX
            .with(|cell| cell.borrow_mut().payload.take())
            .unwrap()
            .unwrap();
        assert_eq!(copied[0], 9);
        data.dwData = 74;
        assert_eq!(callback(&data).0, 0);
        assert!(INBOX.with(|cell| cell.borrow().payload.is_none()));
    }

    #[test]
    fn queued_queries_coalesce_and_keep_status_requests() {
        let (sender, receiver) = mpsc::sync_channel(2);
        let (old_reply, old_result) = mpsc::channel();
        let (new_reply, _new_result) = mpsc::channel();
        let (status_reply, _status_result) = mpsc::channel();
        let request = FileSearchRequest {
            scope: "all".into(),
            query: "first".into(),
            category: "file".into(),
            offset: 0,
            limit: 2,
            sort: "name".into(),
            request_id: 1,
        };
        let mut latest = request.clone();
        latest.query = "latest".into();
        latest.request_id = 2;
        sender.send(Command::Status(status_reply)).unwrap();
        sender.send(Command::Search(latest, new_reply)).unwrap();
        let mut pending = VecDeque::new();
        let selected = coalesce(Command::Search(request, old_reply), &mut pending, &receiver);
        assert!(matches!(selected, Command::Search(request, _) if request.request_id == 2));
        assert_eq!(old_result.recv().unwrap().unwrap_err(), REPLACED);
        assert!(matches!(pending.pop_front(), Some(Command::Status(_))));
        assert!(pending.is_empty());
    }

    #[test]
    fn all_view_file_and_folder_queries_keep_both_categories() {
        let (sender, receiver) = mpsc::sync_channel(2);
        let (file_reply, file_result) = mpsc::channel();
        let (folder_reply, _folder_result) = mpsc::channel();
        let file = FileSearchRequest {
            scope: "all".into(),
            query: "shared input".into(),
            category: "file".into(),
            offset: 0,
            limit: 2,
            sort: "name".into(),
            request_id: 7,
        };
        let mut folder = file.clone();
        folder.category = "folder".into();
        let folder_command = Command::Search(folder, folder_reply);
        assert!(!same_category_search(&folder_command, &file));
        sender.send(folder_command).unwrap();
        let mut pending = VecDeque::new();
        let selected = coalesce(
            Command::Search(file.clone(), file_reply),
            &mut pending,
            &receiver,
        );
        assert!(matches!(selected, Command::Search(request, _) if request.category == "file"));
        assert!(file_result.try_recv().is_err());
        assert!(
            matches!(pending.pop_front(), Some(Command::Search(request, _)) if request.category == "folder")
        );
        let (reply, _result) = mpsc::channel();
        let same_category = Command::Search(file.clone(), reply);
        assert!(same_category_search(&same_category, &file));
    }

    #[test]
    fn status_burst_is_bounded_and_only_a_fixed_batch_is_drained() {
        let (sender, receiver) = mpsc::sync_channel(64);
        let (reply, rejected) = mpsc::channel();
        for _ in 0..48 {
            sender.send(Command::Status(reply.clone())).unwrap();
        }
        let mut pending = VecDeque::new();
        let current = coalesce(Command::Status(reply), &mut pending, &receiver);
        assert!(matches!(current, Command::Status(_)));
        assert_eq!(pending.len(), PENDING_LIMIT);
        assert_eq!(receiver.try_iter().count(), 48 - DRAIN_LIMIT);
        assert_eq!(
            rejected.try_iter().filter(|result| result.is_err()).count(),
            DRAIN_LIMIT - PENDING_LIMIT
        );
    }

    #[test]
    fn published_window_wakes_blocked_message_wait_and_resets_on_drop() {
        let published = Arc::new(AtomicIsize::new(0));
        assert!(!wake(&published));
        let (ready, initialized) = mpsc::channel();
        let (finished, completed) = mpsc::channel();
        let thread_hwnd = published.clone();
        let thread = std::thread::spawn(move || -> Result<(), String> {
            let window = ReplyWindow::create(thread_hwnd)?;
            ready.send(()).map_err(|error| error.to_string())?;
            let mut message = MSG::default();
            let result =
                unsafe { GetMessageW(&mut message, Some(window.hwnd), WAKE_MESSAGE, WAKE_MESSAGE) }
                    .0;
            if result <= 0 || message.message != WAKE_MESSAGE {
                return Err("wake message was not delivered".into());
            }
            unsafe {
                DispatchMessageW(&message);
            }
            drop(window);
            finished.send(()).map_err(|error| error.to_string())?;
            Ok(())
        });
        initialized.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_ne!(published.load(Ordering::Acquire), 0);
        assert!(wake(&published));
        completed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(published.load(Ordering::Acquire), 0);
        assert!(!wake(&published));
        thread.join().unwrap().unwrap();
    }

    #[test]
    fn shutdown_before_window_startup_rejects_requests_without_waiting() {
        let worker = Worker::start();
        worker.shutdown();
        let (reply, response) = mpsc::channel();
        assert!(worker.send(Command::Status(reply)).is_err());
        assert!(matches!(
            response.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
}
