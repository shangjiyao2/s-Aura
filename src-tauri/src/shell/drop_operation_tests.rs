//! 有界 OLE 协议回归：只传递内存中的 DWORD，不访问文件、剪贴板内容或 UI。
//! 每个测试独立初始化 STA；同线程使用真实 GIT，不覆盖真实源的跨 STA 消息泵。
//! COM 回调只记录/返回错误，断言留在 Rust 调用侧，避免 panic 穿过 COM ABI。

use super::{complete_drop, global_table, set_effect, AsyncDropOperation};
use parking_lot::{Mutex, MutexGuard};
use std::marker::PhantomData;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::Arc;
use windows::core::{implement, w, Error, Interface, Ref, BOOL, HRESULT};
use windows::Win32::Foundation::{
    DV_E_FORMATETC, E_ABORT, E_FAIL, E_NOTIMPL, E_POINTER, HGLOBAL, S_OK,
};
use windows::Win32::System::Com::{
    IAdviseSink, IBindCtx, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA,
    DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalFlags, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{
    OleInitialize, OleUninitialize, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::UI::Shell::{IDataObjectAsyncCapability, IDataObjectAsyncCapability_Impl};

// 串行化本模块，避免检查已释放 HGLOBAL 时被另一个协议测试复用句柄。
static PROTOCOL_TESTS: Mutex<()> = Mutex::new(());

struct OleApartment {
    _serial: MutexGuard<'static, ()>,
    _same_thread: PhantomData<Rc<()>>,
}

impl OleApartment {
    fn new() -> Self {
        let serial = PROTOCOL_TESTS.lock();
        unsafe { OleInitialize(None) }.expect("initialize OLE for protocol test");
        Self {
            _serial: serial,
            _same_thread: PhantomData,
        }
    }
}

impl Drop for OleApartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EffectFormat {
    Performed,
    Logical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    GetAsyncMode,
    StartOperation,
    WorkStarted,
    WorkFinished(bool),
    SetData(EffectFormat, u32, bool),
    EndOperation(HRESULT, u32),
    Unexpected(&'static str),
}

#[derive(Default)]
struct Trace {
    events: Vec<Event>,
    violations: Vec<&'static str>,
    borrowed_media: Vec<usize>,
    in_operation: bool,
    drops: usize,
}

type SharedTrace = Arc<Mutex<Trace>>;

#[derive(Default)]
struct Faults {
    get_mode: bool,
    start: bool,
    set_data: bool,
    end: bool,
}

#[implement(IDataObject, IDataObjectAsyncCapability)]
struct FakeDataObject {
    trace: SharedTrace,
    async_enabled: bool,
    faults: Faults,
    performed_format: u16,
    logical_format: u16,
}

impl Drop for FakeDataObject {
    fn drop(&mut self) {
        self.trace.lock().drops += 1;
    }
}

impl FakeDataObject_Impl {
    fn unsupported(&self, method: &'static str) -> Error {
        self.trace.lock().events.push(Event::Unexpected(method));
        E_NOTIMPL.into()
    }

    fn invalid(&self, message: &'static str, status: HRESULT) -> Error {
        self.trace.lock().violations.push(message);
        status.into()
    }
}

impl IDataObject_Impl for FakeDataObject_Impl {
    fn GetData(&self, _format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        Err(self.unsupported("GetData"))
    }

    fn GetDataHere(
        &self,
        _format: *const FORMATETC,
        _medium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(self.unsupported("GetDataHere"))
    }

    fn QueryGetData(&self, _format: *const FORMATETC) -> HRESULT {
        self.unsupported("QueryGetData").code()
    }

    fn GetCanonicalFormatEtc(&self, _input: *const FORMATETC, _output: *mut FORMATETC) -> HRESULT {
        self.unsupported("GetCanonicalFormatEtc").code()
    }

    fn SetData(
        &self,
        format: *const FORMATETC,
        medium: *const STGMEDIUM,
        release: BOOL,
    ) -> windows::core::Result<()> {
        let format =
            unsafe { format.as_ref() }.ok_or_else(|| self.invalid("null FORMATETC", E_POINTER))?;
        let medium =
            unsafe { medium.as_ref() }.ok_or_else(|| self.invalid("null STGMEDIUM", E_POINTER))?;
        let kind = if format.cfFormat == self.performed_format {
            EffectFormat::Performed
        } else if format.cfFormat == self.logical_format {
            EffectFormat::Logical
        } else {
            return Err(self.invalid("unexpected completion format", DV_E_FORMATETC));
        };
        if !format.ptd.is_null()
            || format.dwAspect != DVASPECT_CONTENT.0
            || format.lindex != -1
            || format.tymed != TYMED_HGLOBAL.0 as u32
            || medium.tymed != TYMED_HGLOBAL.0 as u32
            || medium.pUnkForRelease.is_some()
        {
            return Err(self.invalid("invalid completion medium contract", DV_E_FORMATETC));
        }
        // 只在 SetData 调用期间读取借用介质；保留数值副本，不接管/释放调用方的内存。
        let memory = unsafe { medium.u.hGlobal };
        if memory.is_invalid() || unsafe { GlobalSize(memory) } < std::mem::size_of::<u32>() {
            return Err(self.invalid("completion payload is not a DWORD", E_FAIL));
        }
        let pointer = unsafe { GlobalLock(memory) } as *const u32;
        if pointer.is_null() {
            return Err(self.invalid("cannot lock completion payload", E_FAIL));
        }
        let effect = unsafe { pointer.read_unaligned() };
        let _ = unsafe { GlobalUnlock(memory) };
        let mut trace = self.trace.lock();
        trace
            .events
            .push(Event::SetData(kind, effect, release.as_bool()));
        trace.borrowed_media.push(memory.0 as usize);
        if release.as_bool() {
            trace.violations.push("SetData must use fRelease=FALSE");
            return Err(E_FAIL.into());
        }
        if self.faults.set_data {
            return Err(E_NOTIMPL.into());
        }
        Ok(())
    }

    fn EnumFormatEtc(&self, _direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        Err(self.unsupported("EnumFormatEtc"))
    }

    fn DAdvise(
        &self,
        _format: *const FORMATETC,
        _flags: u32,
        _sink: Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(self.unsupported("DAdvise"))
    }

    fn DUnadvise(&self, _connection: u32) -> windows::core::Result<()> {
        Err(self.unsupported("DUnadvise"))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(self.unsupported("EnumDAdvise"))
    }
}

impl IDataObjectAsyncCapability_Impl for FakeDataObject_Impl {
    fn SetAsyncMode(&self, _enabled: BOOL) -> windows::core::Result<()> {
        Err(self.unsupported("SetAsyncMode"))
    }

    fn GetAsyncMode(&self) -> windows::core::Result<BOOL> {
        self.trace.lock().events.push(Event::GetAsyncMode);
        if self.faults.get_mode {
            return Err(E_FAIL.into());
        }
        Ok(self.async_enabled.into())
    }

    fn StartOperation(&self, reserved: Ref<'_, IBindCtx>) -> windows::core::Result<()> {
        let mut trace = self.trace.lock();
        trace.events.push(Event::StartOperation);
        if reserved.as_ref().is_some() {
            trace
                .violations
                .push("StartOperation reserved context must be null");
        }
        if trace.in_operation {
            trace.violations.push("StartOperation called twice");
        }
        if self.faults.start {
            return Err(E_FAIL.into());
        }
        trace.in_operation = true;
        Ok(())
    }

    fn InOperation(&self) -> windows::core::Result<BOOL> {
        Ok(self.trace.lock().in_operation.into())
    }

    fn EndOperation(
        &self,
        status: HRESULT,
        reserved: Ref<'_, IBindCtx>,
        effect: u32,
    ) -> windows::core::Result<()> {
        let mut trace = self.trace.lock();
        trace.events.push(Event::EndOperation(status, effect));
        if reserved.as_ref().is_some() {
            trace
                .violations
                .push("EndOperation reserved context must be null");
        }
        if !trace.in_operation {
            trace
                .violations
                .push("EndOperation without a successful StartOperation");
        }
        trace.in_operation = false;
        if self.faults.end {
            return Err(E_FAIL.into());
        }
        Ok(())
    }
}

fn fake_data(async_enabled: bool, faults: Faults) -> (IDataObject, SharedTrace) {
    // 注册协议格式名不打开剪贴板，也不改变其内容。
    let performed = unsafe { RegisterClipboardFormatW(w!("Performed DropEffect")) };
    let logical = unsafe { RegisterClipboardFormatW(w!("Logical Performed DropEffect")) };
    assert_ne!(performed, 0);
    assert_ne!(logical, 0);
    assert_ne!(performed, logical);
    let trace = Arc::new(Mutex::new(Trace::default()));
    let data = FakeDataObject {
        trace: trace.clone(),
        async_enabled,
        faults,
        performed_format: performed as u16,
        logical_format: logical as u16,
    }
    .into();
    (data, trace)
}

fn assert_events(trace: &SharedTrace, expected: &[Event]) {
    let trace = trace.lock();
    assert!(trace.violations.is_empty(), "{:?}", trace.violations);
    assert_eq!(trace.events, expected);
}

fn assert_released(trace: &SharedTrace) {
    let trace = trace.lock();
    assert_eq!(
        trace.drops, 1,
        "GIT/completion must not retain the fake source"
    );
    assert!(!trace.in_operation);
}

fn assert_git_revoked(cookie: u32) {
    let table = global_table().expect("open GIT for lifetime assertion");
    let mut raw = std::ptr::null_mut();
    let result = unsafe { table.GetInterfaceFromGlobal(cookie, &IDataObject::IID, &mut raw) };
    // 即使断言失败，也释放意外取得的接口，避免测试本身泄漏引用。
    if !raw.is_null() {
        unsafe { drop(IDataObject::from_raw(raw)) };
    }
    assert!(result.is_err(), "revoked GIT cookie still resolves");
    assert!(raw.is_null(), "revoked GIT cookie returned an interface");
}

fn fake_work(trace: &SharedTrace, success: bool) -> Result<(), String> {
    trace.lock().events.push(Event::WorkStarted);
    // 不调用 Shell 服务；只模拟工作返回值，并将完成点放在协议通知之前。
    let result = if success {
        Ok(())
    } else {
        Err("fake work failed".into())
    };
    trace.lock().events.push(Event::WorkFinished(success));
    result
}

fn completion_events(
    performed: DROPEFFECT,
    logical: DROPEFFECT,
    status: HRESULT,
    returned: DROPEFFECT,
) -> [Event; 3] {
    [
        Event::SetData(EffectFormat::Performed, performed.0, false),
        Event::SetData(EffectFormat::Logical, logical.0, false),
        Event::EndOperation(status, returned.0),
    ]
}

fn assert_async_run(faults: Faults, intended: DROPEFFECT, success: bool, completion: [Event; 3]) {
    let (data, trace) = fake_data(true, faults);
    let operation = AsyncDropOperation::prepare(&data, intended)
        .expect("prepare async operation")
        .expect("fake source enables async mode");
    let cookie = operation.cookie.expect("registered GIT cookie");
    assert_eq!(operation.is_copy(), intended == DROPEFFECT_COPY);
    assert_events(&trace, &[Event::GetAsyncMode, Event::StartOperation]);
    drop(operation.data().expect("registered GIT cookie resolves"));
    drop(data);
    assert_eq!(trace.lock().drops, 0, "queued token must retain the source");

    let result = operation.run(|| {
        assert!(
            trace.lock().in_operation,
            "StartOperation must precede work"
        );
        assert_eq!(trace.lock().drops, 0, "completion must retain the source");
        assert_git_revoked(cookie);
        fake_work(&trace, success)
    });
    assert_eq!(
        result,
        if success {
            Ok(())
        } else {
            Err("fake work failed".into())
        }
    );
    let mut expected = vec![
        Event::GetAsyncMode,
        Event::StartOperation,
        Event::WorkStarted,
        Event::WorkFinished(success),
    ];
    expected.extend(completion);
    assert_events(&trace, &expected);
    assert_git_revoked(cookie);
    assert_released(&trace);
}

#[test]
fn protocol_async_copy_finishes_after_successful_work() {
    let _ole = OleApartment::new();
    assert_async_run(
        Faults::default(),
        DROPEFFECT_COPY,
        true,
        completion_events(DROPEFFECT_COPY, DROPEFFECT_COPY, S_OK, DROPEFFECT_COPY),
    );
}

#[test]
fn protocol_optimized_move_finishes_none_with_logical_move() {
    let _ole = OleApartment::new();
    assert_async_run(
        Faults::default(),
        DROPEFFECT_MOVE,
        true,
        completion_events(DROPEFFECT_NONE, DROPEFFECT_MOVE, S_OK, DROPEFFECT_NONE),
    );
}

#[test]
fn protocol_failed_work_finishes_none_with_failure() {
    let _ole = OleApartment::new();
    for intended in [DROPEFFECT_COPY, DROPEFFECT_MOVE] {
        assert_async_run(
            Faults::default(),
            intended,
            false,
            completion_events(DROPEFFECT_NONE, DROPEFFECT_NONE, E_FAIL, DROPEFFECT_NONE),
        );
    }
}

#[test]
fn protocol_async_disabled_uses_synchronous_completion() {
    let _ole = OleApartment::new();
    // 独立列出预期值，不复用生产 completion_effects 作为测试 oracle。
    for (intended, success, performed, logical, returned) in [
        (
            DROPEFFECT_COPY,
            true,
            DROPEFFECT_COPY,
            DROPEFFECT_COPY,
            DROPEFFECT_COPY,
        ),
        (
            DROPEFFECT_MOVE,
            true,
            DROPEFFECT_NONE,
            DROPEFFECT_MOVE,
            DROPEFFECT_NONE,
        ),
        (
            DROPEFFECT_COPY,
            false,
            DROPEFFECT_NONE,
            DROPEFFECT_NONE,
            DROPEFFECT_NONE,
        ),
        (
            DROPEFFECT_MOVE,
            false,
            DROPEFFECT_NONE,
            DROPEFFECT_NONE,
            DROPEFFECT_NONE,
        ),
    ] {
        let (data, trace) = fake_data(false, Faults::default());
        assert!(AsyncDropOperation::prepare(&data, intended)
            .unwrap()
            .is_none());
        assert_events(&trace, &[Event::GetAsyncMode]);
        let result = fake_work(&trace, success);
        assert_eq!(complete_drop(&data, intended, result.is_ok()), returned);
        assert_events(
            &trace,
            &[
                Event::GetAsyncMode,
                Event::WorkStarted,
                Event::WorkFinished(success),
                Event::SetData(EffectFormat::Performed, performed.0, false),
                Event::SetData(EffectFormat::Logical, logical.0, false),
            ],
        );
        drop(data);
        assert_released(&trace);
    }
}

#[test]
fn protocol_get_async_mode_failure_does_not_start() {
    let _ole = OleApartment::new();
    let (data, trace) = fake_data(
        true,
        Faults {
            get_mode: true,
            ..Faults::default()
        },
    );
    let error = AsyncDropOperation::prepare(&data, DROPEFFECT_COPY)
        .err()
        .expect("GetAsyncMode error must propagate");
    assert_eq!(error, Error::from(E_FAIL).to_string());
    assert_events(&trace, &[Event::GetAsyncMode]);
    drop(data);
    assert_released(&trace);
}

#[test]
fn protocol_failed_start_releases_git_without_completion() {
    let _ole = OleApartment::new();
    let (data, trace) = fake_data(
        true,
        Faults {
            start: true,
            ..Faults::default()
        },
    );
    let error = AsyncDropOperation::prepare(&data, DROPEFFECT_MOVE)
        .err()
        .expect("StartOperation error must propagate");
    assert_eq!(error, Error::from(E_FAIL).to_string());
    assert_events(&trace, &[Event::GetAsyncMode, Event::StartOperation]);
    // 失败分支不暴露 cookie；释放唯一调用方引用后析构，证明临时 GIT 注册没有留存。
    drop(data);
    assert_released(&trace);
}

#[test]
fn protocol_dropped_queue_token_cancels_once_and_releases_git() {
    let _ole = OleApartment::new();
    for intended in [DROPEFFECT_COPY, DROPEFFECT_MOVE] {
        let (data, trace) = fake_data(true, Faults::default());
        let operation = AsyncDropOperation::prepare(&data, intended)
            .unwrap()
            .unwrap();
        let cookie = operation.cookie.unwrap();
        assert_events(&trace, &[Event::GetAsyncMode, Event::StartOperation]);
        drop(data);
        assert_eq!(trace.lock().drops, 0);
        drop(operation);
        let mut expected = vec![Event::GetAsyncMode, Event::StartOperation];
        expected.extend(completion_events(
            DROPEFFECT_NONE,
            DROPEFFECT_NONE,
            E_ABORT,
            DROPEFFECT_NONE,
        ));
        assert_events(&trace, &expected);
        assert_git_revoked(cookie);
        assert_released(&trace);
    }
}

#[test]
fn protocol_panicking_work_cancels_once_and_releases_git() {
    let _ole = OleApartment::new();
    let (data, trace) = fake_data(true, Faults::default());
    let operation = AsyncDropOperation::prepare(&data, DROPEFFECT_MOVE)
        .unwrap()
        .unwrap();
    let cookie = operation.cookie.unwrap();
    drop(data);
    let result = catch_unwind(AssertUnwindSafe(|| {
        operation.run(|| {
            assert_git_revoked(cookie);
            trace.lock().events.push(Event::WorkStarted);
            panic!("fake work panic (outside COM callback)");
        })
    }));
    assert!(result.is_err());
    let mut expected = vec![
        Event::GetAsyncMode,
        Event::StartOperation,
        Event::WorkStarted,
    ];
    expected.extend(completion_events(
        DROPEFFECT_NONE,
        DROPEFFECT_NONE,
        E_ABORT,
        DROPEFFECT_NONE,
    ));
    assert_events(&trace, &expected);
    assert_git_revoked(cookie);
    assert_released(&trace);
}

#[test]
fn protocol_set_data_failure_does_not_skip_end_operation() {
    let _ole = OleApartment::new();
    for (intended, success, completion) in [
        (
            DROPEFFECT_COPY,
            true,
            completion_events(DROPEFFECT_COPY, DROPEFFECT_COPY, S_OK, DROPEFFECT_COPY),
        ),
        (
            DROPEFFECT_MOVE,
            true,
            completion_events(DROPEFFECT_NONE, DROPEFFECT_MOVE, S_OK, DROPEFFECT_NONE),
        ),
        (
            DROPEFFECT_MOVE,
            false,
            completion_events(DROPEFFECT_NONE, DROPEFFECT_NONE, E_FAIL, DROPEFFECT_NONE),
        ),
    ] {
        assert_async_run(
            Faults {
                set_data: true,
                ..Faults::default()
            },
            intended,
            success,
            completion,
        );
    }
}

#[test]
fn protocol_end_operation_failure_is_not_retried() {
    let _ole = OleApartment::new();
    for (success, logical, status) in [
        (true, DROPEFFECT_MOVE, S_OK),
        (false, DROPEFFECT_NONE, E_FAIL),
    ] {
        assert_async_run(
            Faults {
                end: true,
                ..Faults::default()
            },
            DROPEFFECT_MOVE,
            success,
            completion_events(DROPEFFECT_NONE, logical, status, DROPEFFECT_NONE),
        );
    }
}

#[test]
fn protocol_borrowed_hglobal_is_released_on_set_data_success_and_error() {
    let _ole = OleApartment::new();
    for reject in [false, true] {
        let (data, trace) = fake_data(
            true,
            Faults {
                set_data: reject,
                ..Faults::default()
            },
        );
        // 单次调用后立即查询句柄状态，不解引用已释放内存，也不再次释放它。
        let result = set_effect(&data, w!("Performed DropEffect"), DROPEFFECT_COPY);
        let handles = trace.lock().borrowed_media.clone();
        assert_eq!(handles.len(), 1);
        let flags = unsafe { GlobalFlags(HGLOBAL(handles[0] as *mut _)) };
        // Windows SDK winbase.h: GMEM_INVALID_HANDLE = 0x8000。
        assert_eq!(flags, 0x8000, "caller must release its borrowed HGLOBAL");
        assert_eq!(result.is_err(), reject);
        assert_events(
            &trace,
            &[Event::SetData(
                EffectFormat::Performed,
                DROPEFFECT_COPY.0,
                false,
            )],
        );
        drop(data);
        assert_released(&trace);
    }
}
