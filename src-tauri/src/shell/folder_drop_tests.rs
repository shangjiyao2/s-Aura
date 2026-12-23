//! 虚拟文件拖入协议回归：只用假 COM 对象，不访问真实桌面、文件或 UI。
//! 回调内只记录参数；断言留在 Rust 调用侧，避免 panic 穿过 COM ABI。
//! 末尾真实 Shell 冒烟测试默认忽略，仅向工作区唯一新目录写入内存合成文件。

use super::{supports_virtual_files, FolderDropSession};
use parking_lot::Mutex;
use std::sync::Arc;
use windows::core::{implement, Error, Interface, Ref, BOOL, HRESULT};
use windows::Win32::Foundation::{DV_E_FORMATETC, E_FAIL, E_NOTIMPL, E_POINTER, POINTL, S_OK};
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT,
    FORMATETC, STGMEDIUM, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, DROPEFFECT, DROPEFFECT_COPY,
    DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CFSTR_FILEDESCRIPTORA, CFSTR_FILEDESCRIPTORW};

struct OleApartment;

impl OleApartment {
    fn new() -> Self {
        unsafe { OleInitialize(None) }.expect("initialize OLE for folder drop test");
        Self
    }
}

impl Drop for OleApartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Enter(String, usize, u32, i32, i32, u32),
    Over(String, u32, i32, i32, u32),
    Leave(String),
    Drop(String, usize, u32, i32, i32, u32),
}

#[derive(Default)]
struct Trace {
    events: Vec<Event>,
    queries: Vec<u16>,
    violations: Vec<&'static str>,
    unexpected: Vec<&'static str>,
    source_drops: usize,
}

type SharedTrace = Arc<Mutex<Trace>>;

#[implement(IDataObject)]
struct FakeDataObject {
    trace: SharedTrace,
    descriptor: Option<u16>,
}

impl Drop for FakeDataObject {
    fn drop(&mut self) {
        self.trace.lock().source_drops += 1;
    }
}

impl FakeDataObject_Impl {
    fn unsupported(&self, method: &'static str) -> Error {
        self.trace.lock().unexpected.push(method);
        E_NOTIMPL.into()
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

    fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
        let Some(format) = (unsafe { format.as_ref() }) else {
            return E_POINTER;
        };
        let mut trace = self.trace.lock();
        trace.queries.push(format.cfFormat);
        if !format.ptd.is_null()
            || format.dwAspect != DVASPECT_CONTENT.0
            || format.lindex != -1
            || format.tymed != TYMED_HGLOBAL.0 as u32
        {
            trace.violations.push("invalid descriptor query contract");
            return DV_E_FORMATETC;
        }
        if Some(format.cfFormat) == self.descriptor {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn GetCanonicalFormatEtc(&self, _input: *const FORMATETC, _output: *mut FORMATETC) -> HRESULT {
        self.unsupported("GetCanonicalFormatEtc").code()
    }

    fn SetData(
        &self,
        _format: *const FORMATETC,
        _medium: *const STGMEDIUM,
        _release: BOOL,
    ) -> windows::core::Result<()> {
        Err(self.unsupported("SetData"))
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

#[derive(Clone, Copy, Default)]
struct Faults {
    enter: bool,
    over: bool,
    drop: bool,
    returned_effect: Option<DROPEFFECT>,
}

#[implement(IDropTarget)]
struct FakeFolderTarget {
    name: String,
    trace: SharedTrace,
    faults: Faults,
}

impl FakeFolderTarget_Impl {
    fn return_effect(&self, effect: *mut DROPEFFECT, fail: bool) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        if let Some(returned) = self.faults.returned_effect {
            unsafe { *effect = returned };
        }
        if fail {
            Err(E_FAIL.into())
        } else {
            Ok(())
        }
    }
}

impl IDropTarget_Impl for FakeFolderTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        self.trace.lock().events.push(Event::Enter(
            self.name.clone(),
            data.as_ref().map(|d| d.as_raw() as usize).unwrap_or(0),
            keys.0,
            point.x,
            point.y,
            unsafe { (*effect).0 },
        ));
        self.return_effect(effect, self.faults.enter)
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        self.trace.lock().events.push(Event::Over(
            self.name.clone(),
            keys.0,
            point.x,
            point.y,
            unsafe { (*effect).0 },
        ));
        self.return_effect(effect, self.faults.over)
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.trace
            .lock()
            .events
            .push(Event::Leave(self.name.clone()));
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        self.trace.lock().events.push(Event::Drop(
            self.name.clone(),
            data.as_ref().map(|d| d.as_raw() as usize).unwrap_or(0),
            keys.0,
            point.x,
            point.y,
            unsafe { (*effect).0 },
        ));
        self.return_effect(effect, self.faults.drop)
    }
}

fn source(trace: &SharedTrace, descriptor: Option<u16>) -> IDataObject {
    FakeDataObject {
        trace: trace.clone(),
        descriptor,
    }
    .into()
}

fn target(trace: &SharedTrace, name: &str, faults: Faults) -> IDropTarget {
    FakeFolderTarget {
        name: name.into(),
        trace: trace.clone(),
        faults,
    }
    .into()
}

fn no_bind(_destination: &str) -> windows::core::Result<IDropTarget> {
    panic!("existing or rejected folder must not be bound again")
}

fn assert_clean(trace: &SharedTrace) {
    let trace = trace.lock();
    assert!(trace.violations.is_empty(), "{:?}", trace.violations);
    assert!(trace.unexpected.is_empty(), "{:?}", trace.unexpected);
}

#[test]
fn virtual_descriptors_are_detected_without_reading_file_contents() {
    let _ole = OleApartment::new();
    let wide = unsafe { RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) } as u16;
    let ansi = unsafe { RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORA) } as u16;
    assert_ne!(wide, 0);
    assert_ne!(ansi, 0);
    for descriptor in [Some(wide), Some(ansi), None] {
        let trace = SharedTrace::default();
        let data = source(&trace, descriptor);
        assert_eq!(supports_virtual_files(&data), descriptor.is_some());
        let queried = trace.lock().queries.clone();
        assert!(!queried.is_empty());
        assert!(queried.iter().all(|cf| *cf == wide || *cf == ansi));
        assert_clean(&trace);
    }
}

#[test]
fn shell_receives_original_object_keys_coordinates_and_copy_only_effect() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let identity = data.as_raw() as usize;
    let point = POINTL { x: -120, y: 450 };
    let keys = MODIFIERKEYS_FLAGS(0x0008);
    let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE;
    let mut session = FolderDropSession::new(&data);
    assert_eq!(
        session
            .hover_with(Some("desktop"), keys, &point, allowed, |dest| Ok(target(
                &trace,
                dest,
                Faults::default()
            )))
            .unwrap(),
        DROPEFFECT_COPY
    );
    assert_eq!(
        session
            .hover_with(Some("desktop"), keys, &point, allowed, no_bind)
            .unwrap(),
        DROPEFFECT_COPY
    );
    assert_eq!(
        session
            .drop_at_with(Some("desktop"), &data, keys, &point, allowed, no_bind)
            .unwrap(),
        DROPEFFECT_COPY
    );
    assert_eq!(
        trace.lock().events,
        vec![
            Event::Enter(
                "desktop".into(),
                identity,
                keys.0,
                point.x,
                point.y,
                DROPEFFECT_COPY.0
            ),
            Event::Over(
                "desktop".into(),
                keys.0,
                point.x,
                point.y,
                DROPEFFECT_COPY.0
            ),
            Event::Over(
                "desktop".into(),
                keys.0,
                point.x,
                point.y,
                DROPEFFECT_COPY.0
            ),
            Event::Drop(
                "desktop".into(),
                identity,
                keys.0,
                point.x,
                point.y,
                DROPEFFECT_COPY.0
            ),
        ]
    );
    session.clear();
    assert_eq!(
        trace.lock().events.len(),
        4,
        "successful Drop must not be followed by Leave"
    );
    drop(data);
    assert_eq!(
        trace.lock().source_drops,
        1,
        "Drop must release the retained source"
    );
    assert_clean(&trace);
}

#[test]
fn changing_folders_leaves_previous_handler_before_entering_new_one() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let identity = data.as_raw() as usize;
    let point = POINTL { x: 15, y: 25 };
    let keys = MODIFIERKEYS_FLAGS(0);
    let mut session = FolderDropSession::new(&data);
    for dest in ["desktop", "portal"] {
        session
            .hover_with(Some(dest), keys, &point, DROPEFFECT_COPY, |name| {
                Ok(target(&trace, name, Faults::default()))
            })
            .unwrap();
    }
    session.clear();
    assert_eq!(
        trace.lock().events,
        vec![
            Event::Enter("desktop".into(), identity, 0, 15, 25, DROPEFFECT_COPY.0),
            Event::Leave("desktop".into()),
            Event::Enter("portal".into(), identity, 0, 15, 25, DROPEFFECT_COPY.0),
            Event::Leave("portal".into()),
        ]
    );
    assert_clean(&trace);
}

#[test]
fn rejected_hover_retains_source_for_reentry_but_clear_releases_it() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let point = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(0);
    let mut session = FolderDropSession::new(&data);
    drop(data);
    assert_eq!(trace.lock().source_drops, 0);
    session
        .hover_with(Some("desktop"), keys, &point, DROPEFFECT_COPY, |dest| {
            Ok(target(&trace, dest, Faults::default()))
        })
        .unwrap();
    assert_eq!(
        session
            .hover_with(None, keys, &point, DROPEFFECT_COPY, no_bind)
            .unwrap(),
        DROPEFFECT_NONE
    );
    assert_eq!(
        trace.lock().source_drops,
        0,
        "invalid hover must allow later reentry"
    );
    session
        .hover_with(Some("portal"), keys, &point, DROPEFFECT_COPY, |dest| {
            Ok(target(&trace, dest, Faults::default()))
        })
        .unwrap();
    session.clear();
    assert_eq!(trace.lock().source_drops, 1);
    assert_eq!(
        trace
            .lock()
            .events
            .iter()
            .filter(|event| matches!(event, Event::Leave(_)))
            .count(),
        2
    );
    assert_clean(&trace);
}

#[test]
fn rejected_drop_never_calls_handler_and_releases_retained_source() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let point = POINTL { x: 0, y: 0 };
    let mut session = FolderDropSession::new(&data);
    assert_eq!(
        session
            .drop_at_with(
                None,
                &data,
                MODIFIERKEYS_FLAGS(0),
                &point,
                DROPEFFECT_COPY,
                no_bind
            )
            .unwrap(),
        DROPEFFECT_NONE
    );
    assert!(trace.lock().events.is_empty());
    drop(data);
    assert_eq!(trace.lock().source_drops, 1);
    assert_clean(&trace);
}

#[test]
fn move_only_or_explicit_shift_is_rejected_without_binding_shell() {
    let _ole = OleApartment::new();
    for (keys, allowed) in [
        (MODIFIERKEYS_FLAGS(0), DROPEFFECT_MOVE),
        (
            MODIFIERKEYS_FLAGS(0x0004),
            DROPEFFECT_COPY | DROPEFFECT_MOVE,
        ),
    ] {
        let trace = SharedTrace::default();
        let data = source(&trace, None);
        let point = POINTL { x: 0, y: 0 };
        let mut session = FolderDropSession::new(&data);
        assert_eq!(
            session
                .hover_with(Some("desktop"), keys, &point, allowed, no_bind)
                .unwrap(),
            DROPEFFECT_NONE
        );
        assert_eq!(
            session
                .drop_at_with(Some("desktop"), &data, keys, &point, allowed, no_bind)
                .unwrap(),
            DROPEFFECT_NONE
        );
        assert!(trace.lock().events.is_empty());
        assert_clean(&trace);
    }
}

#[test]
fn handler_cannot_report_move_when_only_copy_was_allowed() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let point = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(0);
    let mut session = FolderDropSession::new(&data);
    let faults = Faults {
        returned_effect: Some(DROPEFFECT_MOVE),
        ..Faults::default()
    };
    assert_eq!(
        session
            .hover_with(Some("desktop"), keys, &point, DROPEFFECT_COPY, |dest| Ok(
                target(&trace, dest, faults)
            ))
            .unwrap(),
        DROPEFFECT_NONE
    );
    assert_eq!(
        session
            .drop_at_with(
                Some("desktop"),
                &data,
                keys,
                &point,
                DROPEFFECT_COPY,
                no_bind
            )
            .unwrap(),
        DROPEFFECT_NONE
    );
    assert!(!trace
        .lock()
        .events
        .iter()
        .any(|event| matches!(event, Event::Drop(..))));
    assert_clean(&trace);
}

#[test]
fn failed_bind_never_enters_handler() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let mut session = FolderDropSession::new(&data);
    assert!(session
        .hover_with(
            Some("desktop"),
            MODIFIERKEYS_FLAGS(0),
            &POINTL { x: 0, y: 0 },
            DROPEFFECT_COPY,
            |_| Err(E_FAIL.into())
        )
        .is_err());
    assert!(trace.lock().events.is_empty());
    session.clear();
    drop(data);
    assert_eq!(trace.lock().source_drops, 1);
    assert_clean(&trace);
}

#[test]
fn failed_enter_and_over_leave_handler_and_allow_safe_retry() {
    let _ole = OleApartment::new();
    for faults in [
        Faults {
            enter: true,
            ..Faults::default()
        },
        Faults {
            over: true,
            ..Faults::default()
        },
    ] {
        let trace = SharedTrace::default();
        let data = source(&trace, None);
        let point = POINTL { x: 0, y: 0 };
        let keys = MODIFIERKEYS_FLAGS(0);
        let mut session = FolderDropSession::new(&data);
        let entered = session.hover_with(Some("desktop"), keys, &point, DROPEFFECT_COPY, |dest| {
            Ok(target(&trace, dest, faults))
        });
        if faults.enter {
            assert!(entered.is_err());
        } else {
            assert_eq!(entered.unwrap(), DROPEFFECT_COPY);
            assert!(session
                .hover_with(Some("desktop"), keys, &point, DROPEFFECT_COPY, no_bind)
                .is_err());
        }
        assert_eq!(
            trace.lock().events.last(),
            Some(&Event::Leave("desktop".into()))
        );
        session
            .hover_with(Some("portal"), keys, &point, DROPEFFECT_COPY, |dest| {
                Ok(target(&trace, dest, Faults::default()))
            })
            .unwrap();
        session.clear();
        assert_clean(&trace);
    }
}

#[test]
fn failed_drop_leaves_handler_and_releases_source_without_reporting_success() {
    let _ole = OleApartment::new();
    let trace = SharedTrace::default();
    let data = source(&trace, None);
    let point = POINTL { x: 0, y: 0 };
    let keys = MODIFIERKEYS_FLAGS(0);
    let mut session = FolderDropSession::new(&data);
    session
        .hover_with(Some("desktop"), keys, &point, DROPEFFECT_COPY, |dest| {
            Ok(target(
                &trace,
                dest,
                Faults {
                    drop: true,
                    ..Faults::default()
                },
            ))
        })
        .unwrap();
    assert!(session
        .drop_at_with(
            Some("desktop"),
            &data,
            keys,
            &point,
            DROPEFFECT_COPY,
            no_bind
        )
        .is_err());
    assert_eq!(
        trace.lock().events.last(),
        Some(&Event::Leave("desktop".into()))
    );
    drop(data);
    assert_eq!(trace.lock().source_drops, 1);
    assert_clean(&trace);
}

mod real_shell_smoke {
    use super::*;
    use std::mem::ManuallyDrop;
    use windows::core::w;
    use windows::Win32::System::Com::{DATADIR_GET, STGMEDIUM_0, TYMED_ISTREAM};
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Ole::ReleaseStgMedium;
    use windows::Win32::UI::Shell::{
        SHCreateMemStream, SHCreateStdEnumFmtEtc, CFSTR_FILECONTENTS, FD_ATTRIBUTES, FD_FILESIZE,
        FILEDESCRIPTORW,
    };

    #[derive(Default)]
    struct SmokeTrace {
        requests: Vec<(u16, i32)>,
        effects: Vec<u32>,
    }

    #[implement(IDataObject)]
    struct VirtualFiles {
        files: Vec<(String, Vec<u8>)>,
        descriptor: u16,
        contents: u16,
        preferred: u16,
        performed: u16,
        logical: u16,
        trace: Arc<Mutex<SmokeTrace>>,
    }

    fn format(cf: u16, index: i32, tymed: u32) -> FORMATETC {
        FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: index,
            tymed,
        }
    }

    fn global_medium(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }?;
        let mut medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: handle },
            pUnkForRelease: ManuallyDrop::new(None),
        };
        let destination = unsafe { GlobalLock(handle) } as *mut u8;
        if destination.is_null() {
            unsafe { ReleaseStgMedium(&mut medium) };
            return Err(E_FAIL.into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination, bytes.len());
            let _ = GlobalUnlock(handle);
        }
        Ok(medium)
    }

    impl VirtualFiles_Impl {
        fn accepts(&self, fmt: &FORMATETC) -> bool {
            if !fmt.ptd.is_null() || fmt.dwAspect != DVASPECT_CONTENT.0 {
                return false;
            }
            if fmt.cfFormat == self.descriptor || fmt.cfFormat == self.preferred {
                fmt.lindex == -1 && fmt.tymed & TYMED_HGLOBAL.0 as u32 != 0
            } else if fmt.cfFormat == self.contents {
                (fmt.lindex == -1 || (fmt.lindex >= 0 && (fmt.lindex as usize) < self.files.len()))
                    && fmt.tymed & (TYMED_ISTREAM.0 as u32 | TYMED_HGLOBAL.0 as u32) != 0
            } else {
                false
            }
        }
    }

    impl IDataObject_Impl for VirtualFiles_Impl {
        fn GetData(&self, fmt: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            let fmt = unsafe { fmt.as_ref() }.ok_or(Error::from(E_POINTER))?;
            self.trace.lock().requests.push((fmt.cfFormat, fmt.lindex));
            if !self.accepts(fmt) {
                return Err(DV_E_FORMATETC.into());
            }
            if fmt.cfFormat == self.preferred {
                return global_medium(&DROPEFFECT_COPY.0.to_ne_bytes());
            }
            if fmt.cfFormat == self.descriptor {
                let mut bytes = (self.files.len() as u32).to_ne_bytes().to_vec();
                for (name, content) in &self.files {
                    let mut filename = [0u16; 260];
                    for (slot, unit) in filename.iter_mut().zip(name.encode_utf16()) {
                        *slot = unit;
                    }
                    let descriptor = FILEDESCRIPTORW {
                        dwFlags: (FD_ATTRIBUTES.0 | FD_FILESIZE.0) as u32,
                        dwFileAttributes: 0x80,
                        nFileSizeLow: content.len() as u32,
                        cFileName: filename,
                        ..Default::default()
                    };
                    // FILEDESCRIPTORW 为 packed Win32 布局，逐字节复制而不创建未对齐引用。
                    let raw = unsafe {
                        std::slice::from_raw_parts(
                            std::ptr::addr_of!(descriptor).cast::<u8>(),
                            std::mem::size_of::<FILEDESCRIPTORW>(),
                        )
                    };
                    bytes.extend_from_slice(raw);
                }
                return global_medium(&bytes);
            }
            let (_, bytes) = self
                .files
                .get(fmt.lindex as usize)
                .ok_or(Error::from(DV_E_FORMATETC))?;
            if fmt.tymed & TYMED_ISTREAM.0 as u32 != 0 {
                let stream =
                    unsafe { SHCreateMemStream(Some(bytes)) }.ok_or(Error::from(E_FAIL))?;
                Ok(STGMEDIUM {
                    tymed: TYMED_ISTREAM.0 as u32,
                    u: STGMEDIUM_0 {
                        pstm: ManuallyDrop::new(Some(stream)),
                    },
                    pUnkForRelease: ManuallyDrop::new(None),
                })
            } else {
                global_medium(bytes)
            }
        }

        fn GetDataHere(
            &self,
            _fmt: *const FORMATETC,
            _medium: *mut STGMEDIUM,
        ) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, fmt: *const FORMATETC) -> HRESULT {
            match unsafe { fmt.as_ref() } {
                Some(fmt) if self.accepts(fmt) => S_OK,
                Some(_) => DV_E_FORMATETC,
                None => E_POINTER,
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            _fmt: *const FORMATETC,
            _output: *mut FORMATETC,
        ) -> HRESULT {
            E_NOTIMPL
        }

        fn SetData(
            &self,
            fmt: *const FORMATETC,
            medium: *const STGMEDIUM,
            release: BOOL,
        ) -> windows::core::Result<()> {
            let fmt = unsafe { fmt.as_ref() }.ok_or(Error::from(E_POINTER))?;
            let medium_ref = unsafe { medium.as_ref() }.ok_or(Error::from(E_POINTER))?;
            if (fmt.cfFormat == self.performed || fmt.cfFormat == self.logical)
                && medium_ref.tymed == TYMED_HGLOBAL.0 as u32
            {
                let handle = unsafe { medium_ref.u.hGlobal };
                if unsafe { GlobalSize(handle) } >= std::mem::size_of::<u32>() {
                    let pointer = unsafe { GlobalLock(handle) } as *const u32;
                    if !pointer.is_null() {
                        self.trace
                            .lock()
                            .effects
                            .push(unsafe { pointer.read_unaligned() });
                        let _ = unsafe { GlobalUnlock(handle) };
                    }
                }
            }
            // Shell 可提交 TargetCLSID 等额外回执；接受并遵守 fRelease 的所有权约定。
            if release.as_bool() {
                let mut owned = unsafe { medium.read() };
                unsafe { ReleaseStgMedium(&mut owned) };
            }
            Ok(())
        }

        fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
            if direction != DATADIR_GET.0 as u32 {
                return Err(E_NOTIMPL.into());
            }
            unsafe {
                SHCreateStdEnumFmtEtc(&[
                    format(self.descriptor, -1, TYMED_HGLOBAL.0 as u32),
                    format(
                        self.contents,
                        -1,
                        TYMED_ISTREAM.0 as u32 | TYMED_HGLOBAL.0 as u32,
                    ),
                    format(self.preferred, -1, TYMED_HGLOBAL.0 as u32),
                ])
            }
        }

        fn DAdvise(
            &self,
            _fmt: *const FORMATETC,
            _flags: u32,
            _sink: Ref<'_, IAdviseSink>,
        ) -> windows::core::Result<u32> {
            Err(E_NOTIMPL.into())
        }
        fn DUnadvise(&self, _connection: u32) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }
        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    #[test]
    #[ignore = "writes synthetic files to a unique workspace folder using the real Windows Shell"]
    fn real_shell_materializes_unicode_and_multiple_virtual_files() {
        let _ole = OleApartment::new();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap();
        let destination = root
            .join(".smoke-test/virtual-drop-20261215")
            .join(format!("shell-smoke-{}", uuid::Uuid::new_v4()));
        assert!(destination.starts_with(&root));
        assert!(!destination.exists());
        std::fs::create_dir_all(&destination).unwrap();
        let destination = destination.canonicalize().unwrap();
        assert!(destination.starts_with(&root));
        let files = vec![
            (
                "远程-file-1.txt".to_string(),
                b"synthetic remote file one\n".to_vec(),
            ),
            (
                "remote-file-2.bin".to_string(),
                vec![0, 1, 2, 127, 128, 255],
            ),
        ];
        let trace = Arc::new(Mutex::new(SmokeTrace::default()));
        let descriptor = unsafe { RegisterClipboardFormatW(CFSTR_FILEDESCRIPTORW) } as u16;
        let contents = unsafe { RegisterClipboardFormatW(CFSTR_FILECONTENTS) } as u16;
        let data: IDataObject = VirtualFiles {
            files: files.clone(),
            descriptor,
            contents,
            preferred: unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) } as u16,
            performed: unsafe { RegisterClipboardFormatW(w!("Performed DropEffect")) } as u16,
            logical: unsafe { RegisterClipboardFormatW(w!("Logical Performed DropEffect")) } as u16,
            trace: trace.clone(),
        }
        .into();
        assert!(supports_virtual_files(&data));
        let mut session = FolderDropSession::new(&data);
        let raw_destination = destination.to_str().unwrap();
        // 只读诊断 canonicalize 的扩展路径前缀，避免把路径解析失败误认成虚拟数据失败。
        let extended_item: windows::core::Result<windows::Win32::UI::Shell::IShellItem> = unsafe {
            windows::Win32::UI::Shell::SHCreateItemFromParsingName(
                &windows::core::HSTRING::from(raw_destination),
                None,
            )
        };
        match extended_item {
            Err(error) => println!("extended path SHCreateItemFromParsingName: {error:?}"),
            Ok(item) => {
                let extended_target: windows::core::Result<IDropTarget> = unsafe {
                    item.BindToHandler(None, &windows::Win32::UI::Shell::BHID_SFUIObject)
                };
                println!(
                    "extended path BindToHandler: {:?}",
                    extended_target.map(|_| ())
                );
            }
        }
        let destination_text = raw_destination
            .strip_prefix(r"\\?\")
            .unwrap_or(raw_destination);
        let point = POINTL { x: 0, y: 0 };
        let keys = MODIFIERKEYS_FLAGS(0);
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        assert_eq!(
            session
                .hover(Some(destination_text), keys, &point, allowed)
                .unwrap(),
            DROPEFFECT_COPY
        );
        assert!(
            !trace.lock().requests.iter().any(|(cf, _)| *cf == contents),
            "hover must not fetch file contents"
        );
        let effect = session
            .drop_at(Some(destination_text), &data, keys, &point, allowed)
            .unwrap();
        assert_eq!(effect, DROPEFFECT_COPY);
        for (name, expected) in &files {
            assert_eq!(std::fs::read(destination.join(name)).unwrap(), *expected);
        }
        assert_eq!(
            std::fs::read_dir(&destination).unwrap().count(),
            files.len()
        );
        assert!(trace
            .lock()
            .requests
            .iter()
            .any(|(cf, index)| *cf == contents && *index == 0));
        assert!(trace
            .lock()
            .requests
            .iter()
            .any(|(cf, index)| *cf == contents && *index == 1));
        assert!(trace
            .lock()
            .effects
            .iter()
            .all(|effect| effect & DROPEFFECT_MOVE.0 == 0));
        println!(
            "real Shell virtual drop smoke artifacts: {}",
            destination.display()
        );
    }
}
