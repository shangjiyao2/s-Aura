//! OLE 拖出（T3-7，需求 P0-5"拖出到资源管理器"）与剪贴板复制（Ctrl+C）。
//!
//! FIX-022（v1.1.4）：DoDragDrop 必须在**拥有鼠标手势的输入线程**（栅栏 UI
//! 线程）上同步执行——这是 OS 的标准用法。此前在 shell 工作线程/独立线程
//! 上代发拖拽，DoDragDrop 会进入退化忙转（实测单线程 100% CPU 永不返回，
//! v1.1.2/v1.1.3 两次卡死均系于此）。栅栏线程常驻消息泵，数据对象与其同
//! 套间：落点程序（微信/资源管理器）拖放中取数为零跨线程等待，拖放后的
//! 延迟取数也永久有泵服务。
//!
//! Ctrl+C 复制走 shell 工作线程（有泵）：与右键菜单"复制"同一条已验证
//! 可用的剪贴板通路（数据对象活在被泵线程上，粘贴方 GetData 随时可达）。

use windows::core::implement;
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK,
};
use windows::Win32::System::Com::{
    IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleSetClipboard, DROPEFFECT,
    DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use windows::Win32::System::SystemServices::{
    MODIFIERKEYS_FLAGS, MK_LBUTTON, MK_RBUTTON,
};
use super::selection::{show_selection_error, ShellSelection};

#[implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: windows::core::BOOL,
        grfkeystate: MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate & (MK_LBUTTON | MK_RBUTTON)) == MODIFIERKEYS_FLAGS(0) {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> windows::core::HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// SHL-01：与菜单共用父项验证；混选仅使用完整绝对项聚合的数据对象。
/// 同父项保留 FIX-023 父文件夹 IDataObject / 默认对象回退通路。
fn data_object_for(ids: &[String]) -> Result<IDataObject, String> {
    ShellSelection::parse(ids)
        .and_then(|selection| selection.data_object())
        .inspect_err(|e| {
            // 复制和拖出都是 fire-and-forget；失败必须可见，不能仅写日志。
            show_selection_error(None, e);
        })
}

/// 在**当前线程**同步发起系统拖拽（FIX-022：调用方必须是栅栏 UI 线程，
/// 即按住鼠标的输入线程；WebView 回退层仍经 shell 工作线程调用）。
pub fn drag_out_inline(ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    tracing::info!(count = ids.len(), "drag out start");
    unsafe {
        let data = match data_object_for(ids) {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e, "drag out failed");
                return;
            }
        };
        let source: IDropSource = DropSource.into();
        let mut effect = DROPEFFECT(0);
        let hr = DoDragDrop(
            &data,
            &source,
            DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
            &mut effect,
        );
        tracing::info!(hr = ?hr, effect = effect.0, "drag out returned");
    }
}

/// Ctrl+C：把所选项以"复制"语义放上 OLE 剪贴板（在 shell 工作线程执行，
/// 该线程常驻消息泵服务粘贴方的跨进程 GetData）。
pub fn copy_to_clipboard(ids: &[String]) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    unsafe {
        let data = data_object_for(ids)?;
        // Preferred DropEffect = COPY|LINK（对齐资源管理器"复制"）：
        // 粘贴方按复制处理，不会移动源文件
        if let Err(e) = set_preferred_effect(&data, (DROPEFFECT_COPY | DROPEFFECT_LINK).0)
        {
            tracing::debug!(error = %e, "set preferred drop effect");
        }
        OleSetClipboard(&data).map_err(|e| format!("OleSetClipboard: {e}"))
    }
}

unsafe fn set_preferred_effect(data: &IDataObject, effect: u32) -> Result<(), String> {
    let cf = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
    if cf == 0 {
        return Err("RegisterClipboardFormatW failed".into());
    }
    let hg = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>())
        .map_err(|e| format!("GlobalAlloc: {e}"))?;
    let p = GlobalLock(hg) as *mut u32;
    if p.is_null() {
        return Err("GlobalLock failed".into());
    }
    *p = effect;
    let _ = GlobalUnlock(hg);
    let fmt = FORMATETC {
        cfFormat: cf as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: hg },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    };
    // fRelease=TRUE：介质所有权移交数据对象
    data.SetData(&fmt, &medium, true)
        .map_err(|e| format!("SetData: {e}"))
}
