//! 在同一可执行文件的专用 helper 模式内提取 Shell 图像，主进程不加载扩展。
use base64::Engine;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const PROTOCOL: u32 = 1;
const MAX_REQUEST: u64 = 96 * 1024;
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_millis(2500);
const HELPER_FLAG: &str = "--saura-shell-image-helper";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub protocol: u32,
    pub request_id: String,
    pub id: String,
    pub size: u32,
    pub mode: String,
    pub version: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Response {
    protocol: u32,
    request_id: String,
    version: String,
    width: u32,
    height: u32,
    payload: String,
    error: Option<String>,
}

fn version(id: &str) -> String {
    // 与DirEntry::metadata保持不跟随链接的语义，并共用目录大小归一化规则。
    std::fs::symlink_metadata(id)
        .map(|meta| super::enumerate::metadata_version(&meta))
        .unwrap_or_default()
}

pub(crate) fn maybe_run_helper() -> Option<i32> {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(HELPER_FLAG)) {
        return None;
    }
    if std::env::args().nth(2).as_deref() == Some("--probe-before-read") {
        std::thread::sleep(Duration::from_secs(30));
        return Some(0);
    }
    let result = (|| -> Result<(), String> {
        let mut bytes = Vec::new();
        std::io::stdin()
            .take(MAX_REQUEST + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_REQUEST {
            return Err("Image request too large".into());
        }
        let request: Request = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        validate_request(&request)?;
        if request.mode == "probe-hang" {
            std::thread::sleep(Duration::from_secs(30));
            return Ok(());
        }
        if request.mode == "probe-crash" {
            return Err("Injected image helper failure".into());
        }
        if request.mode == "probe-oversize" {
            std::io::stdout()
                .write_all(&vec![b'x'; MAX_RESPONSE + 1])
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        unsafe {
            windows::Win32::System::Ole::OleInitialize(None).map_err(|e| e.to_string())?;
        }
        let mut response = Response {
            protocol: PROTOCOL,
            request_id: request.request_id.clone(),
            version: request.version.clone(),
            width: 0,
            height: 0,
            payload: String::new(),
            error: None,
        };
        let extracted = if request.mode == "probe" {
            Ok((1, 1, vec![0, 0, 0, 255]))
        } else {
            if !request.version.is_empty() && version(&request.id) != request.version {
                Err("Image source changed before extraction".into())
            } else {
                super::icon::extract_raw_direct(&request.id, request.size)
            }
        };
        match extracted {
            Ok((w, h, pixels)) => {
                if w == 0
                    || h == 0
                    || w > 1024
                    || h > 1024
                    || pixels.len() != w as usize * h as usize * 4
                {
                    response.error = Some("Invalid image dimensions".into());
                } else if !request.version.is_empty() && version(&request.id) != request.version {
                    response.error = Some("Image source changed during extraction".into());
                } else {
                    response.width = w;
                    response.height = h;
                    response.payload = base64::engine::general_purpose::STANDARD.encode(pixels);
                }
            }
            Err(error) => response.error = Some(error),
        }
        unsafe {
            windows::Win32::System::Ole::OleUninitialize();
        }
        let output = serde_json::to_vec(&response).map_err(|e| e.to_string())?;
        if output.len() > MAX_RESPONSE {
            return Err("Image response too large".into());
        }
        std::io::stdout()
            .write_all(&output)
            .map_err(|e| e.to_string())?;
        Ok(())
    })();
    Some(if result.is_ok() { 0 } else { 2 })
}

fn validate_request(request: &Request) -> Result<(), String> {
    if request.protocol != PROTOCOL
        || request.request_id.is_empty()
        || request.request_id.len() > 80
        || request.id.len() > 32768
        || !(16..=256).contains(&request.size)
        || !matches!(
            request.mode.as_str(),
            "raw" | "probe" | "probe-hang" | "probe-crash" | "probe-oversize" | "probe-start-hang"
        )
    {
        return Err("Invalid image helper request".into());
    }
    Ok(())
}

struct Job(HANDLE);
impl Job {
    fn new() -> Result<Self, String> {
        unsafe {
            let handle =
                CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(|e| e.to_string())?;
            let job = Self(handle);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            )
            .map_err(|e| e.to_string())?;
            Ok(job)
        }
    }
    fn assign(&self, child: &Child) -> Result<(), String> {
        unsafe {
            AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle()))
                .map_err(|e| e.to_string())
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct ManagedChild {
    child: Child,
    _job: Job,
}
impl Drop for ManagedChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Slot;
fn slots() -> &'static (Mutex<usize>, Condvar) {
    static S: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    S.get_or_init(|| (Mutex::new(0), Condvar::new()))
}
impl Slot {
    fn acquire(deadline: Instant) -> Result<Self, String> {
        let (count, changed) = slots();
        let mut count = count.lock();
        while *count >= 2 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("Image helper capacity timeout".into());
            }
            changed.wait_for(&mut count, remaining);
        }
        *count += 1;
        Ok(Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        let (count, changed) = slots();
        *count.lock() -= 1;
        changed.notify_one();
    }
}

fn execute(request: &Request, timeout: Duration) -> Result<(u32, u32, Vec<u8>), String> {
    validate_request(request)?;
    let deadline = Instant::now() + timeout;
    let _slot = Slot::acquire(deadline)?;
    let job = Job::new()?;
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command.arg(HELPER_FLAG);
    if request.mode == "probe-start-hang" {
        command.arg("--probe-before-read");
    }
    let child = command
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut child = ManagedChild { child, _job: job };
    child._job.assign(&child.child)?;
    // helper 首先等待完整 stdin；加入 Job 后才给请求，父进程提前退出也会关闭管道。
    let bytes = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_REQUEST {
        return Err("Image request too large".into());
    }
    let mut stdin = child
        .child
        .stdin
        .take()
        .ok_or("Image helper stdin unavailable")?;
    let (write_tx, write_rx) = mpsc::channel();
    let writer = std::thread::spawn(move || {
        let result = stdin.write_all(&bytes).map_err(|e| e.to_string());
        let _ = write_tx.send(result);
    });
    let mut stdout = child
        .child
        .stdout
        .take()
        .ok_or("Image helper stdout unavailable")?;
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = (&mut stdout)
            .take((MAX_RESPONSE + 1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
            .map_err(|e| e.to_string());
        let _ = tx.send(result);
    });
    let result = (|| {
        let mut output = None;
        let mut status = None;
        let mut write_done = false;
        let mut lifecycle_reported = false;
        loop {
            if !write_done {
                match write_rx.try_recv() {
                    Ok(Ok(())) => write_done = true,
                    Ok(Err(error)) => return Err(error),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("Image request writer disappeared".into())
                    }
                    _ => {}
                }
            }
            if write_done && !lifecycle_reported && request.request_id == "diagnostic-lifecycle" {
                std::thread::sleep(Duration::from_millis(100));
                println!("{}", child.child.id());
                lifecycle_reported = true;
            }
            if output.is_none() {
                match rx.try_recv() {
                    Ok(Ok(bytes)) => {
                        if bytes.len() > MAX_RESPONSE {
                            return Err("Image response exceeded limit".into());
                        }
                        output = Some(bytes);
                    }
                    Ok(Err(e)) => return Err(e),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("Image response channel closed".into())
                    }
                    _ => {}
                }
            }
            if status.is_none() {
                status = child.child.try_wait().map_err(|e| e.to_string())?;
            }
            if let (Some(bytes), Some(status)) = (&output, status) {
                if !status.success() {
                    return Err("Image helper exited unsuccessfully".into());
                }
                return decode(request, bytes);
            }
            if Instant::now() >= deadline {
                return Err("Image helper timed out".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })();
    drop(child);
    let _ = reader.join();
    let _ = writer.join();
    result
}

fn decode(request: &Request, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let response: Response = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if response.protocol != PROTOCOL
        || response.request_id != request.request_id
        || response.version != request.version
    {
        return Err("Stale or incompatible image response".into());
    }
    if let Some(error) = response.error {
        return Err(error);
    }
    let (w, h) = (response.width, response.height);
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return Err("Invalid image dimensions".into());
    }
    let pixels = base64::engine::general_purpose::STANDARD
        .decode(response.payload)
        .map_err(|e| e.to_string())?;
    if pixels.len() != w as usize * h as usize * 4 {
        return Err("Invalid image payload length".into());
    }
    Ok((w, h, pixels))
}

pub(crate) fn extract_raw(id: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    extract_raw_versioned(id, size, "")
}

pub(crate) fn extract_raw_versioned(
    id: &str,
    size: u32,
    expected_version: &str,
) -> Result<(u32, u32, Vec<u8>), String> {
    let request = Request {
        protocol: PROTOCOL,
        request_id: uuid::Uuid::new_v4().to_string(),
        id: id.into(),
        size: size.clamp(16, 256),
        mode: "raw".into(),
        // 版本来自枚举快照；可能阻塞的文件元数据查询仅在 helper 内进行。
        version: expected_version.into(),
    };
    execute(&request, DEADLINE)
}

/// 只读诊断入口：验证协议、超时终止和异常恢复；不运行桌面/托盘/配置。
pub(crate) fn diagnostic(mode: &str) -> Result<(), String> {
    let lifecycle = mode == "lifecycle";
    let request = Request {
        protocol: PROTOCOL,
        request_id: if lifecycle {
            "diagnostic-lifecycle"
        } else {
            "diagnostic"
        }
        .into(),
        id: if mode == "probe-start-hang" {
            "a".repeat(32768)
        } else {
            String::new()
        },
        size: 16,
        mode: if lifecycle { "probe-hang" } else { mode }.into(),
        version: String::new(),
    };
    execute(
        &request,
        if lifecycle {
            Duration::from_secs(30)
        } else {
            Duration::from_millis(500)
        },
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_version_matches_enumerator_metadata() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let entry = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten()
            .find(|entry| entry.path() == path).unwrap();
        let enumerated = super::super::enumerate::metadata_version(&entry.metadata().unwrap());
        assert_eq!(version(path.to_str().unwrap()), enumerated,
            "Directory allocation size must not invalidate an enumerated icon request");
    }
    fn request() -> Request {
        Request {
            protocol: PROTOCOL,
            request_id: "a".into(),
            id: "file".into(),
            size: 48,
            mode: "raw".into(),
            version: "v1".into(),
        }
    }
    fn response() -> Response {
        Response {
            protocol: PROTOCOL,
            request_id: "a".into(),
            version: "v1".into(),
            width: 1,
            height: 1,
            payload: base64::engine::general_purpose::STANDARD.encode([0, 0, 0, 255]),
            error: None,
        }
    }
    #[test]
    fn stale_response_is_rejected() {
        let mut r = response();
        r.version = "v0".into();
        assert!(decode(&request(), &serde_json::to_vec(&r).unwrap()).is_err());
    }
    #[test]
    fn dimensions_and_payload_are_checked() {
        let mut r = response();
        r.width = 1025;
        assert!(decode(&request(), &serde_json::to_vec(&r).unwrap()).is_err());
        r.width = 2;
        assert!(decode(&request(), &serde_json::to_vec(&r).unwrap()).is_err());
    }
    #[test]
    fn protocol_is_versioned() {
        let mut r = request();
        r.protocol = 2;
        assert!(validate_request(&r).is_err());
        assert_eq!(
            decode(&request(), &serde_json::to_vec(&response()).unwrap())
                .unwrap()
                .2
                .len(),
            4
        );
    }
}
