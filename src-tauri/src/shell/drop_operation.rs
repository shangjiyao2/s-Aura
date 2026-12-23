//! DND-01/02：Shell 优化移动与异步拖放的完成协议。
//! https://learn.microsoft.com/en-us/windows/win32/shell/datascenarios
//! IFileOperation 已执行物理移动时，最终不能再返回 MOVE 要求源删除原件。

use windows::core::{w, Interface, GUID};
use windows::Win32::Foundation::{GlobalFree, E_ABORT, E_FAIL, S_OK};
use windows::Win32::System::Com::{
    CoCreateInstance, IDataObject, IGlobalInterfaceTable, CLSCTX_INPROC_SERVER, DVASPECT_CONTENT,
    FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{ReleaseStgMedium, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::UI::Shell::IDataObjectAsyncCapability;

// Windows SDK cguid.h / uuid.lib 的固定 CLSID（已核对 SDK 定义）。直接使用值，
// 避免 staticlib 构建要求 Rust 打包 uuid.lib；实际 COM 调用仍由系统提供。
const CLSID_STD_GLOBAL_INTERFACE_TABLE: GUID =
    GUID::from_u128(0x00000323_0000_0000_c000_000000000046);

fn global_table() -> Result<IGlobalInterfaceTable, String> {
    unsafe {
        CoCreateInstance(
            &CLSID_STD_GLOBAL_INTERFACE_TABLE,
            None,
            CLSCTX_INPROC_SERVER,
        )
    }
    .map_err(|e| format!("create global interface table: {e}"))
}

#[derive(Debug, PartialEq)]
struct CompletionEffects {
    performed: DROPEFFECT,
    logical: DROPEFFECT,
    returned: DROPEFFECT,
}

fn completion_effects(intended: DROPEFFECT, success: bool) -> CompletionEffects {
    if !success {
        return CompletionEffects {
            performed: DROPEFFECT_NONE,
            logical: DROPEFFECT_NONE,
            returned: DROPEFFECT_NONE,
        };
    }
    if intended == DROPEFFECT_COPY {
        CompletionEffects {
            performed: intended,
            logical: intended,
            returned: intended,
        }
    } else {
        // 优化移动：目标已经移动文件。NONE 阻止源再次删除；logical 保留真实用户意图。
        CompletionEffects {
            performed: DROPEFFECT_NONE,
            logical: intended,
            returned: DROPEFFECT_NONE,
        }
    }
}

fn set_effect(
    data: &IDataObject,
    name: windows::core::PCWSTR,
    effect: DROPEFFECT,
) -> Result<(), String> {
    unsafe {
        let format = RegisterClipboardFormatW(name);
        if format == 0 {
            return Err("RegisterClipboardFormatW failed".into());
        }
        let memory =
            GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>()).map_err(|e| e.to_string())?;
        let pointer = GlobalLock(memory) as *mut u32;
        if pointer.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err("GlobalLock failed".into());
        }
        *pointer = effect.0;
        let _ = GlobalUnlock(memory);
        let format = FORMATETC {
            cfFormat: format as u16,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        // fRelease=FALSE：源按契约复制介质，本方在成功/失败路径均释放自己的 HGLOBAL。
        let result = data
            .SetData(&format, &medium, false)
            .map_err(|e| e.to_string());
        ReleaseStgMedium(&mut medium);
        result
    }
}

/// 只能在实际操作结束后调用；返回给同步 Drop 或异步 EndOperation 的安全效果。
pub(crate) fn complete_drop(data: &IDataObject, intended: DROPEFFECT, success: bool) -> DROPEFFECT {
    let effects = completion_effects(intended, success);
    for (format, value) in [
        (w!("Performed DropEffect"), effects.performed),
        (w!("Logical Performed DropEffect"), effects.logical),
    ] {
        if let Err(error) = set_effect(data, format, value) {
            // 部分非 Shell 源不支持 SetData；即使如此也不返回 MOVE 让它删除原件。
            tracing::warn!(%error, "cannot publish completed drop effect");
        }
    }
    effects.returned
}

fn run_then_complete<T>(
    work: impl FnOnce() -> Result<T, String>,
    finish: impl FnOnce(bool),
) -> Result<T, String> {
    let result = work();
    finish(result.is_ok());
    result
}

/// 仅 cookie 和数值效果跨线程，不把 apartment-bound COM 指针强行标成 Send。
/// 排队失败/请求被丢弃时 Drop 会取消 StartOperation 并撤销 GIT 注册。
pub struct AsyncDropOperation {
    cookie: Option<u32>,
    started: bool,
    intended: DROPEFFECT,
}

impl AsyncDropOperation {
    pub fn is_copy(&self) -> bool {
        self.intended == DROPEFFECT_COPY
    }

    pub fn prepare(data: &IDataObject, intended: DROPEFFECT) -> Result<Option<Self>, String> {
        let Ok(capability) = data.cast::<IDataObjectAsyncCapability>() else {
            return Ok(None);
        };
        if !unsafe { capability.GetAsyncMode() }
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Ok(None);
        }
        let table = match global_table() {
            Ok(table) => table,
            Err(error) => {
                tracing::warn!(%error, "async drop unavailable; completing synchronously");
                return Ok(None);
            }
        };
        let cookie = match unsafe { table.RegisterInterfaceInGlobal(data, &IDataObject::IID) } {
            Ok(cookie) => cookie,
            Err(error) => {
                tracing::warn!(%error, "cannot marshal data object; completing synchronously");
                return Ok(None);
            }
        };
        let mut operation = Self {
            cookie: Some(cookie),
            started: false,
            intended,
        };
        unsafe { capability.StartOperation(None) }.map_err(|e| e.to_string())?;
        operation.started = true;
        Ok(Some(operation))
    }

    fn data(&self) -> Result<IDataObject, String> {
        let cookie = self
            .cookie
            .ok_or("async drop registration already released")?;
        let table = global_table()?;
        let mut raw = std::ptr::null_mut();
        unsafe {
            let result = table.GetInterfaceFromGlobal(cookie, &IDataObject::IID, &mut raw);
            let data = if raw.is_null() {
                None
            } else {
                Some(IDataObject::from_raw(raw))
            };
            result.map_err(|e| e.to_string())?;
            data.ok_or_else(|| "GIT returned a null data object".into())
        }
    }

    fn revoke(&mut self) {
        let Some(cookie) = self.cookie else { return };
        match global_table().and_then(|table| {
            unsafe { table.RevokeInterfaceFromGlobal(cookie) }.map_err(|e| e.to_string())
        }) {
            Ok(()) => {
                self.cookie = None;
            }
            Err(error) => tracing::error!(%error, "cannot revoke async drop registration"),
        }
    }

    /// Shell STA 已初始化 OLE。先取得本线程代理，再执行工作，最后通知源结束。
    pub fn run(mut self, work: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let data = self.data()?;
        let capability = data
            .cast::<IDataObjectAsyncCapability>()
            .map_err(|e| e.to_string())?;
        let completion = AsyncCompletion {
            data,
            capability: Some(capability),
            intended: self.intended,
        };
        self.started = false; // 完成义务交给本线程 guard；失败/退出时也要 EndOperation。
        self.revoke();
        run_then_complete(work, |success| completion.finish(success))
    }
}

impl Drop for AsyncDropOperation {
    fn drop(&mut self) {
        if self.started {
            if let Ok(data) = self.data() {
                if let Ok(capability) = data.cast::<IDataObjectAsyncCapability>() {
                    let effect = complete_drop(&data, self.intended, false);
                    let _ = unsafe { capability.EndOperation(E_ABORT, None, effect.0) };
                }
            }
        }
        self.revoke();
    }
}

struct AsyncCompletion {
    data: IDataObject,
    capability: Option<IDataObjectAsyncCapability>,
    intended: DROPEFFECT,
}

impl AsyncCompletion {
    fn finish(mut self, success: bool) {
        if let Some(capability) = self.capability.take() {
            let effect = complete_drop(&self.data, self.intended, success);
            let status = if success { S_OK } else { E_FAIL };
            if let Err(error) = unsafe { capability.EndOperation(status, None, effect.0) } {
                tracing::warn!(%error, "cannot finish async data transfer");
            }
        }
    }
}

impl Drop for AsyncCompletion {
    fn drop(&mut self) {
        if let Some(capability) = self.capability.take() {
            let effect = complete_drop(&self.data, self.intended, false);
            let _ = unsafe { capability.EndOperation(E_ABORT, None, effect.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use windows::Win32::System::Ole::DROPEFFECT_MOVE;

    #[test]
    fn optimized_move_never_requests_source_deletion() {
        let effects = completion_effects(DROPEFFECT_MOVE, true);
        assert_eq!(effects.performed, DROPEFFECT_NONE);
        assert_eq!(effects.returned, DROPEFFECT_NONE);
        assert_eq!(effects.logical, DROPEFFECT_MOVE);
    }

    #[test]
    fn completed_copy_retains_copy_semantics() {
        let effects = completion_effects(DROPEFFECT_COPY, true);
        assert_eq!(effects.performed, DROPEFFECT_COPY);
        assert_eq!(effects.returned, DROPEFFECT_COPY);
        assert_eq!(effects.logical, DROPEFFECT_COPY);
    }

    #[test]
    fn failure_never_publishes_successful_copy_or_move() {
        for intended in [DROPEFFECT_COPY, DROPEFFECT_MOVE] {
            let effects = completion_effects(intended, false);
            assert_eq!(effects.performed, DROPEFFECT_NONE);
            assert_eq!(effects.logical, DROPEFFECT_NONE);
            assert_eq!(effects.returned, DROPEFFECT_NONE);
        }
    }

    #[test]
    fn success_is_reported_only_after_work() {
        let calls = RefCell::new(Vec::new());
        run_then_complete(
            || {
                calls.borrow_mut().push("work");
                Ok(())
            },
            |success| {
                assert!(success);
                calls.borrow_mut().push("complete");
            },
        )
        .unwrap();
        assert_eq!(*calls.borrow(), ["work", "complete"]);
    }

    #[test]
    fn failure_is_reported_after_work_without_success() {
        let calls = RefCell::new(Vec::new());
        let result: Result<(), String> = run_then_complete(
            || {
                calls.borrow_mut().push("failed work");
                Err("cancelled".into())
            },
            |success| {
                assert!(!success);
                calls.borrow_mut().push("abort");
            },
        );
        assert_eq!(result.unwrap_err(), "cancelled");
        assert_eq!(*calls.borrow(), ["failed work", "abort"]);
    }

    #[test]
    fn async_token_is_send_without_a_raw_com_pointer() {
        fn assert_send<T: Send>() {}
        assert_send::<AsyncDropOperation>();
    }
}

#[cfg(test)]
#[path = "drop_operation_tests.rs"]
mod protocol_tests;
