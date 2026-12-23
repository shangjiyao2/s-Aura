//! 检查更新（v1.1，需求 P1-4）：拉取 version.json 比较版本，发现新版后
//! 经托盘菜单项 / 原生 Toast / `update-available` 事件三路提醒。
//! HTTP 走系统 WinHTTP（零新增依赖，TLS/代理由系统承担）；
//! 联网仅限本模块（需求 R5），不下载任何文件，仅提示前往下载页。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::config::ConfigState;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// version.json 响应体上限（防异常源撑爆内存）
const MAX_BODY: usize = 64 * 1024;
/// 自动检查节流：24 小时
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// 启动后延迟检查，避开启动高峰
const STARTUP_DELAY_SECS: u64 = 8;

/// 最近一次发现的新版本（托盘菜单注入用）
static LATEST: Mutex<Option<UpdateInfo>> = Mutex::new(None);

/// version.json 契约（deployment.md §更新源）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub notes_en: String,
    /// 下载页/更新包地址
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckOutcome {
    /// "upToDate" | "updateAvailable" | "ignored" | "unconfigured" | "failed"
    pub status: &'static str,
    pub current: &'static str,
    pub info: Option<UpdateInfo>,
    pub error: Option<String>,
}

impl CheckOutcome {
    fn of(status: &'static str, info: Option<UpdateInfo>, error: Option<String>) -> Self {
        Self { status, current: APP_VERSION, info, error }
    }

    pub fn failed(error: String) -> Self {
        Self::of("failed", None, Some(error))
    }
}

pub fn latest() -> Option<UpdateInfo> {
    LATEST.lock().clone()
}

fn parse_ver(s: &str) -> (u64, u64, u64) {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let mut it = s.split('.').map(|p| {
        p.trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0)
    });
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    parse_ver(remote) > parse_ver(current)
}

/// 更新源内容消毒（审计 v1.1 #6）：字段限长、剔除控制字符，
/// 防止被劫持的源撑爆托盘菜单/Toast 渲染。
fn sanitize(mut info: UpdateInfo) -> UpdateInfo {
    fn clean(s: &str, max: usize) -> String {
        s.chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(max)
            .collect()
    }
    info.version = info
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
        .take(32)
        .collect();
    info.notes = clean(&info.notes, 2000);
    info.notes_en = clean(&info.notes_en, 2000);
    info.url = clean(info.url.trim(), 2048).replace('\n', "");
    info
}

/// 校验并用系统默认浏览器打开 http(s) 链接。
pub fn open_url_checked(url: &str) -> Result<(), String> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("only http(s) URLs are allowed".into());
    }
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let url_w: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url_w.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
    Ok(())
}

/// 打开托盘"发现新版本"对应的下载页；无 URL 时退回设置窗口。
pub fn open_latest(app: &AppHandle) {
    let url = latest().map(|i| i.url).unwrap_or_default();
    if open_url_checked(&url).is_err() {
        if let Err(error) = crate::settings_window::request_open(app, "about") {
            tracing::error!(%error, "open update settings failed");
        }
    }
}

/// 核心检查流程；manual=true 为设置页手动触发（忽略"忽略此版本"）。
pub fn check_and_announce(app: &AppHandle, manual: bool) -> CheckOutcome {
    let (url, ignored) = {
        let state = app.state::<ConfigState>();
        let s = state.settings.lock();
        (s.update_url.trim().to_string(), s.ignored_update_version.clone())
    };
    if url.is_empty() {
        return CheckOutcome::of("unconfigured", None, None);
    }
    let body = match http_get(&url) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "update check failed");
            return CheckOutcome::failed(e);
        }
    };
    let info: UpdateInfo = match serde_json::from_slice(&body) {
        Ok(i) => sanitize(i),
        Err(e) => return CheckOutcome::failed(format!("invalid version.json: {e}")),
    };
    if !is_newer(&info.version, APP_VERSION) {
        return CheckOutcome::of("upToDate", Some(info), None);
    }
    if !manual && info.version == ignored {
        return CheckOutcome::of("ignored", Some(info), None);
    }
    announce(app, &info, manual);
    CheckOutcome::of("updateAvailable", Some(info), None)
}

/// 新版本提醒分发：托盘菜单项 + 前端事件；静默检查额外弹原生 Toast。
fn announce(app: &AppHandle, info: &UpdateInfo, manual: bool) {
    *LATEST.lock() = Some(info.clone());
    crate::tray::refresh_labels(app);
    let _ = app.emit("update-available", info.clone());
    if !manual && !info.url.is_empty() {
        let en = crate::tray::effective_lang(app).starts_with("en");
        let msg = if en {
            format!("New version v{} available", info.version)
        } else {
            format!("发现新版本 v{}", info.version)
        };
        let action = if en { "View" } else { "查看" }.to_string();
        crate::native::notify(crate::native::NativeEvent::UpdateToast {
            msg,
            action,
            url: info.url.clone(),
        });
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 启动静默检查（需求 P1-4）：延迟 8s、24h 节流、可在设置关闭。
pub fn spawn_startup_check(app: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("saura-update".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(STARTUP_DELAY_SECS));
            let (enabled, url, last) = {
                let state = app.state::<ConfigState>();
                let s = state.settings.lock();
                (
                    s.auto_check_update,
                    s.update_url.trim().to_string(),
                    s.last_update_check,
                )
            };
            if !enabled || url.is_empty() {
                return;
            }
            let now = unix_now();
            if now.saturating_sub(last) < CHECK_INTERVAL_SECS {
                return;
            }
            let outcome = check_and_announce(&app, false);
            if outcome.status != "failed" {
                let state = app.state::<ConfigState>();
                let mut s = state.settings.lock().clone();
                s.last_update_check = now;
                let _ = state.save_settings(s);
            }
            tracing::info!(status = outcome.status, "startup update check done");
        });
}

// ---------- WinHTTP GET ----------

/// 手写 URL 解析（仅 http/https，host[:port]/path），避免引入 url crate。
fn split_url(url: &str) -> Result<(bool, String, u16, String), String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("only http(s) URLs are supported".into());
    };
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rfind(':') {
        Some(i)
            if !hostport[i + 1..].is_empty()
                && hostport[i + 1..].chars().all(|c| c.is_ascii_digit()) =>
        {
            (
                &hostport[..i],
                hostport[i + 1..].parse::<u16>().map_err(|_| "bad port")?,
            )
        }
        _ => (hostport, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("empty host".into());
    }
    Ok((secure, host.to_string(), port, path.to_string()))
}

fn http_get(url: &str) -> Result<Vec<u8>, String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    };

    /// WinHTTP 句柄 RAII 守卫
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    let (secure, host, port, path) = split_url(url)?;
    let host_w: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut session = WinHttpOpen(
            w!("s-Aura-Update"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            // 旧系统不支持自动代理探测时回退无代理
            session = WinHttpOpen(
                w!("s-Aura-Update"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if session.is_null() {
            return Err(win_err("WinHttpOpen"));
        }
        let session = H(session);
        let _ = WinHttpSetTimeouts(session.0, 8000, 8000, 8000, 15000);

        let conn = WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), port, 0);
        if conn.is_null() {
            return Err(win_err("WinHttpConnect"));
        }
        let conn = H(conn);

        let flags = if secure {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if req.is_null() {
            return Err(win_err("WinHttpOpenRequest"));
        }
        let req = H(req);

        WinHttpSendRequest(req.0, None, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse: {e}"))?;

        let mut status: u32 = 0;
        let mut len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut _),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("WinHttpQueryHeaders: {e}"))?;
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }

        let mut body: Vec<u8> = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable: {e}"))?;
            if avail == 0 {
                break;
            }
            if body.len() + avail as usize > MAX_BODY {
                return Err("response too large".into());
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            WinHttpReadData(
                req.0,
                chunk.as_mut_ptr() as *mut _,
                avail,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData: {e}"))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        Ok(body)
    }
}

fn win_err(api: &str) -> String {
    format!("{api}: {}", windows::core::Error::from_win32())
}
