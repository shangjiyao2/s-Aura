//! 虚拟文件拖入：在落靶所属 STA 上复用 Shell 文件夹 IDropTarget。
//! 不展开远程 FileContents，不代发完成回执；传输与异步源生命周期由 Shell 管理。

use windows::core::HSTRING;
use windows::Win32::Foundation::{POINTL, S_OK};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::{IDropTarget, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName, CFSTR_FILEDESCRIPTORA,
    CFSTR_FILEDESCRIPTORW,
};

/// 只查询声明的格式，悬停时不得下载文件内容或把远程文件当成本机路径。
pub(crate) fn supports_virtual_files(data: &IDataObject) -> bool {
    [CFSTR_FILEDESCRIPTORW, CFSTR_FILEDESCRIPTORA]
        .into_iter()
        .any(|name| unsafe {
            let format = RegisterClipboardFormatW(name);
            format != 0
                && data.QueryGetData(&FORMATETC {
                    cfFormat: format as u16,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                }) == S_OK
        })
}

fn bind_folder(destination: &str) -> windows::core::Result<IDropTarget> {
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(destination), None)?;
        folder.BindToHandler(None, &BHID_SFUIObject)
    }
}

/// 远程文件只接收复制，不能因源允许 MOVE 就要求删除服务器上的原文件。
fn copy_effects(keys: MODIFIERKEYS_FLAGS, allowed: DROPEFFECT) -> DROPEFFECT {
    if keys.0 & 0x0004 != 0 && keys.0 & 0x0008 == 0 {
        DROPEFFECT_NONE
    } else {
        DROPEFFECT(allowed.0 & DROPEFFECT_COPY.0)
    }
}

struct ActiveFolder {
    destination: String,
    target: IDropTarget,
}

pub(crate) struct FolderDropSession {
    data: Option<IDataObject>,
    active: Option<ActiveFolder>,
}

impl FolderDropSession {
    pub(crate) fn new(data: &IDataObject) -> Self {
        Self {
            data: Some(data.clone()),
            active: None,
        }
    }

    fn leave_folder(&mut self) {
        if let Some(active) = self.active.take() {
            if let Err(error) = unsafe { active.target.DragLeave() } {
                tracing::debug!(%error, "virtual file drag leave failed");
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.leave_folder();
        self.data = None;
    }

    pub(crate) fn hover(
        &mut self,
        destination: Option<&str>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        allowed: DROPEFFECT,
    ) -> windows::core::Result<DROPEFFECT> {
        self.hover_with(destination, keys, point, allowed, bind_folder)
    }

    fn hover_with(
        &mut self,
        destination: Option<&str>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        allowed: DROPEFFECT,
        bind: impl FnOnce(&str) -> windows::core::Result<IDropTarget>,
    ) -> windows::core::Result<DROPEFFECT> {
        let allowed = copy_effects(keys, allowed);
        let Some(destination) = destination.filter(|_| self.data.is_some()) else {
            self.leave_folder();
            return Ok(DROPEFFECT_NONE);
        };
        if allowed == DROPEFFECT_NONE {
            self.leave_folder();
            return Ok(DROPEFFECT_NONE);
        }
        if self.active.as_ref().map(|a| a.destination.as_str()) != Some(destination) {
            self.leave_folder();
            let target = bind(destination)?;
            let mut effect = allowed;
            let result = unsafe { target.DragEnter(self.data.as_ref(), keys, *point, &mut effect) };
            if let Err(error) = result {
                let _ = unsafe { target.DragLeave() };
                return Err(error);
            }
            self.active = Some(ActiveFolder {
                destination: destination.into(),
                target,
            });
            return Ok(DROPEFFECT(effect.0 & allowed.0));
        }
        let mut effect = allowed;
        let result = unsafe {
            self.active
                .as_ref()
                .unwrap()
                .target
                .DragOver(keys, *point, &mut effect)
        };
        if let Err(error) = result {
            self.leave_folder();
            return Err(error);
        }
        Ok(DROPEFFECT(effect.0 & allowed.0))
    }

    pub(crate) fn drop_at(
        &mut self,
        destination: Option<&str>,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        allowed: DROPEFFECT,
    ) -> windows::core::Result<DROPEFFECT> {
        self.drop_at_with(destination, data, keys, point, allowed, bind_folder)
    }

    fn drop_at_with(
        &mut self,
        destination: Option<&str>,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        allowed: DROPEFFECT,
        bind: impl FnOnce(&str) -> windows::core::Result<IDropTarget>,
    ) -> windows::core::Result<DROPEFFECT> {
        // Drop 的最终落点必须重新确认；不能把旧传送门目标带到桌面或拒收区。
        let result = self.hover_with(destination, keys, point, allowed, bind);
        let preview = match result {
            Ok(effect) if effect != DROPEFFECT_NONE => effect,
            other => {
                self.clear();
                return other;
            }
        };
        let active = self.active.take().unwrap();
        let mut effect = preview;
        let result = unsafe { active.target.Drop(data, keys, *point, &mut effect) };
        if result.is_err() {
            let _ = unsafe { active.target.DragLeave() };
        }
        self.data = None;
        result.map(|_| DROPEFFECT(effect.0 & copy_effects(keys, allowed).0))
    }
}

impl Drop for FolderDropSession {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
#[path = "folder_drop_tests.rs"]
mod tests;
