//! 外部拖入：区分裸桌面/拒收区域；效果协商、实际文件操作、完成通知保持一致。

use windows::core::implement;
use windows::Win32::Foundation::{HWND, POINTL, S_OK};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use super::with_ui;
use crate::shell::drop_operation::{complete_drop, AsyncDropOperation};
use crate::shell::folder_drop::{supports_virtual_files, FolderDropSession};
use crate::shell::ShellHandle;

#[implement(IDropTarget)]
pub struct FenceDropTarget {
    pub hwnd: isize,
    pub paths: std::cell::RefCell<Vec<String>>,
    virtual_drop: std::cell::RefCell<Option<VirtualDrop>>,
    drag_epoch: std::cell::Cell<u64>,
}

struct VirtualDrop {
    session: FolderDropSession,
    desktop: Option<String>,
}

impl VirtualDrop {
    fn new(data: &IDataObject) -> Self {
        Self {
            session: FolderDropSession::new(data),
            desktop: crate::shell::desktop_dirs().first()
                .map(|path| path.to_string_lossy().into_owned()),
        }
    }
}

const MK_CONTROL: u32 = 0x0008;
const MK_SHIFT: u32 = 0x0004;

fn force_copy_of(keystate: MODIFIERKEYS_FLAGS) -> Option<bool> {
    if keystate.0 & MK_CONTROL != 0 {
        Some(true)
    } else if keystate.0 & MK_SHIFT != 0 {
        Some(false)
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
enum DropTarget {
    Fence { id: String, fingerprint: String },
    Portal { id: String, path: String },
    Desktop,
    Rejected,
}

fn virtual_destination(target: &DropTarget, desktop: Option<&str>) -> Option<String> {
    match target {
        DropTarget::Desktop | DropTarget::Fence { .. } => desktop.map(str::to_owned),
        DropTarget::Portal { path, .. } => Some(path.clone()),
        DropTarget::Rejected => None,
    }
}

/// 文件夹菜单在 Drop 返回前完成选择；引用目录不是一次文件传输。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FolderDropChoice {
    Reference,
    Transfer(DROPEFFECT),
    Cancel,
}

impl FolderDropChoice {
    pub(super) fn from_command(command: u32, intended: DROPEFFECT) -> Self {
        match command {
            1 => Self::Reference,
            2 if intended == DROPEFFECT_COPY || intended == DROPEFFECT_MOVE => {
                Self::Transfer(intended)
            }
            _ => Self::Cancel,
        }
    }
}

fn classify_target(candidate: Option<DropTarget>, blank: bool, source_kind: u8) -> DropTarget {
    if source_kind == 2 {
        return DropTarget::Rejected;
    }
    match candidate {
        Some(DropTarget::Portal { .. }) if source_kind != 0 => DropTarget::Rejected,
        Some(target) => target,
        None if source_kind == 0 && blank => DropTarget::Desktop,
        None => DropTarget::Rejected,
    }
}

/// 显式修饰键不能被偷偷降级；默认效果可在源允许的 Copy/Move 中选择。
fn choose_effect(default_copy: bool, forced_copy: Option<bool>, allowed: DROPEFFECT) -> DROPEFFECT {
    let copy = forced_copy.unwrap_or(default_copy);
    let preferred = if copy {
        DROPEFFECT_COPY
    } else {
        DROPEFFECT_MOVE
    };
    if allowed.0 & preferred.0 != 0 {
        return preferred;
    }
    if forced_copy.is_some() {
        return DROPEFFECT_NONE;
    }
    let fallback = if copy {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    if allowed.0 & fallback.0 != 0 {
        fallback
    } else {
        DROPEFFECT_NONE
    }
}

fn portal_effect(
    paths: &[String],
    dest: &str,
    forced_copy: Option<bool>,
    allowed: DROPEFFECT,
    mut same_volume: impl FnMut(&str, &str) -> bool,
) -> DROPEFFECT {
    if paths.is_empty() {
        return DROPEFFECT_NONE;
    }
    // 对整个 payload 只选择一次语义，再把确定结果传给 Shell，避免混合卷逐项重算。
    let default_copy = !paths.iter().all(|path| same_volume(path, dest));
    choose_effect(default_copy, forced_copy, allowed)
}

impl FenceDropTarget_Impl {
    fn restore_virtual_drop(&self, epoch: u64, drop: VirtualDrop) -> bool {
        if epoch != self.drag_epoch.get() {
            // Shell 消息泵中的嵌套 Leave/Enter 已撤销本次手势，不能复活旧会话。
            return false;
        }
        *self.virtual_drop.borrow_mut() = Some(drop);
        true
    }

    fn target_at(&self, point: &POINTL) -> DropTarget {
        let source_kind = super::self_drag_kind();
        with_ui(|ui| {
            let Some(win) = ui.win_by_hwnd(self.hwnd) else {
                return DropTarget::Rejected;
            };
            let x = (point.x - win.spec.x) as f32 / win.spec.scale;
            let y = (point.y - win.spec.y) as f32 / win.spec.scale;
            let candidate = ui.ext_drop_target(self.hwnd, x, y).map(|(id, portal)| {
                if portal {
                    ui.portal_lookup(&id)
                        .map(|(_, path, _)| DropTarget::Portal { id, path })
                        .unwrap_or(DropTarget::Rejected)
                } else {
                    DropTarget::Fence {
                        id,
                        fingerprint: win.spec.fingerprint.clone(),
                    }
                }
            });
            // None 不等于桌面：不可用/加载中传送门、收纳条、折叠标题、Toast 均拒收。
            classify_target(
                candidate,
                ui.is_blank_drop_point(self.hwnd, x, y),
                source_kind,
            )
        })
        .unwrap_or(DropTarget::Rejected)
    }

    fn effect(
        &self,
        target: &DropTarget,
        paths: &[String],
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> DROPEFFECT {
        if paths.is_empty() {
            return DROPEFFECT_NONE;
        }
        match target {
            DropTarget::Portal { path, .. } => portal_effect(
                paths,
                path,
                force_copy_of(keys),
                allowed,
                ShellHandle::same_volume,
            ),
            DropTarget::Fence { .. } | DropTarget::Desktop => {
                choose_effect(false, force_copy_of(keys), allowed)
            }
            DropTarget::Rejected => DROPEFFECT_NONE,
        }
    }

    fn update_target(
        &self,
        point: &POINTL,
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> DROPEFFECT {
        let epoch = self.drag_epoch.get();
        let target = self.target_at(point);
        let id = match &target {
            DropTarget::Fence { id, .. } | DropTarget::Portal { id, .. } => Some(id.clone()),
            _ => None,
        };
        with_ui(|ui| {
            if ui.ext_drop != id {
                ui.ext_drop = id;
                ui.redraw(self.hwnd);
            }
        });
        if target == DropTarget::Desktop && !crate::desktop::click_through::ext_drag_armed() {
            // 虚拟落靶也必须结束当前 Shell hover，不能保留已离开的文件夹。
            let virtual_drop = self.virtual_drop.borrow_mut().take();
            if let Some(mut drop) = virtual_drop {
                let _ = drop.session.hover(None, keys, point, allowed);
                self.restore_virtual_drop(epoch, drop);
            }
            return DROPEFFECT_NONE;
        }
        // Shell 调用可能泵消息；不得持有 Ui 或 RefCell 借用跨入 COM。
        let virtual_drop = self.virtual_drop.borrow_mut().take();
        if let Some(mut drop) = virtual_drop {
            let destination = virtual_destination(&target, drop.desktop.as_deref());
            let result = drop.session.hover(destination.as_deref(), keys, point, allowed);
            if !self.restore_virtual_drop(epoch, drop) {
                return DROPEFFECT_NONE;
            }
            return result.unwrap_or_else(|error| {
                tracing::warn!(%error, "virtual file drag hover failed");
                DROPEFFECT_NONE
            });
        }
        self.effect(&target, &self.paths.borrow(), keys, allowed)
    }

    fn clear(&self) {
        self.drag_epoch.set(self.drag_epoch.get().wrapping_add(1));
        self.paths.borrow_mut().clear();
        let virtual_drop = self.virtual_drop.borrow_mut().take();
        drop(virtual_drop);
        with_ui(|ui| {
            if ui.ext_drop.take().is_some() {
                ui.redraw(self.hwnd);
            }
        });
    }
}

impl IDropTarget_Impl for FenceDropTarget_Impl {
    fn DragEnter(
        &self,
        data: windows::core::Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(windows::Win32::Foundation::E_POINTER.into());
        }
        self.clear();
        if let Some(data) = data.as_ref() {
            if !has_file_paths(data) && supports_virtual_files(data) {
                tracing::info!("virtual file drag enter");
                *self.virtual_drop.borrow_mut() = Some(VirtualDrop::new(data));
            } else {
                *self.paths.borrow_mut() = extract_paths(data);
            }
        }
        unsafe {
            *effect = self.update_target(point, keys, *effect);
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(windows::Win32::Foundation::E_POINTER.into());
        }
        unsafe {
            *effect = self.update_target(point, keys, *effect);
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        self.clear();
        Ok(())
    }

    fn Drop(
        &self,
        data: windows::core::Ref<'_, IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        if effect.is_null() {
            return Err(windows::Win32::Foundation::E_POINTER.into());
        }
        let allowed = unsafe { *effect };
        unsafe {
            *effect = DROPEFFECT_NONE;
        }
        let Some(data) = data.as_ref() else {
            self.clear();
            return Ok(());
        };
        // 重新检查当前落点/Ready 状态，不信任上一次 DragOver 的缓存目标。
        let target = self.target_at(point);
        let virtual_drop = self.virtual_drop.borrow_mut().take();
        if let Some(mut drop) = virtual_drop {
            let destination = virtual_destination(&target, drop.desktop.as_deref());
            self.clear();
            // 原始 IDataObject、完整 Shell 生命周期和系统回执均由文件夹处理器接管。
            // 不调用 complete_drop，也不预测下载文件名；文件落盘后 watcher 正常归栏。
            match drop.session.drop_at(destination.as_deref(), data, keys, point, allowed) {
                Ok(result) => {
                    tracing::info!(effect = result.0, "virtual file drop handed to Shell");
                    unsafe { *effect = result };
                }
                Err(error) => tracing::warn!(%error, "virtual file drop failed"),
            }
            return Ok(());
        }
        let paths = extract_paths(data);
        let intended = self.effect(&target, &paths, keys, allowed);
        self.clear(); // 此后仍使用本次 paths/intended，不能再从已清空缓存推导效果。
        if intended == DROPEFFECT_NONE {
            return Ok(());
        }

        let intended = if target == DropTarget::Desktop
            && paths.len() == 1
            && std::fs::metadata(&paths[0])
                .map(|m| m.is_dir())
                .unwrap_or(false)
        {
            // 同步菜单在无 Ui 借用时运行。源的 Drop 尚未返回，临时 CF_HDROP 数据仍有效。
            // 选择传输后继续下面的 checked 操作，真实完成前绝不回报 COPY/MOVE。
            match super::choose_folder_drop(self.hwnd, point.x, point.y, intended) {
                FolderDropChoice::Transfer(effect) => effect,
                FolderDropChoice::Reference => {
                    super::create_portal_at(self.hwnd, paths[0].clone(), point.x, point.y);
                    // 只建立源目录引用，不宣称复制，也不要求源删除目录。
                    complete_drop(data, intended, false);
                    return Ok(());
                }
                FolderDropChoice::Cancel => {
                    complete_drop(data, intended, false);
                    return Ok(());
                }
            }
        } else {
            intended
        };

        let Some(shell) = with_ui(|ui| ui.shell.clone()) else {
            return Ok(());
        };
        match target {
            DropTarget::Portal { path, .. } => {
                match AsyncDropOperation::prepare(data, intended) {
                    Ok(Some(operation)) => {
                        // StartOperation 已成功。仅协商支持异步的源才能在实际工作前返回。
                        // 最终 SetData/EndOperation 由 Shell STA 在实际完成后执行。
                        match shell.import_folder_async(paths, path, operation) {
                            Ok(()) => unsafe {
                                *effect = if intended == DROPEFFECT_COPY {
                                    DROPEFFECT_COPY
                                } else {
                                    DROPEFFECT_NONE
                                };
                            },
                            Err(error) => {
                                tracing::warn!(%error, "cannot queue folder drop");
                            }
                        }
                    }
                    Ok(None) => {
                        let result =
                            shell.import_folder_checked(paths, path, intended == DROPEFFECT_COPY);
                        unsafe {
                            *effect = complete_drop(data, intended, result.is_ok());
                        }
                        if let Err(error) = result {
                            tracing::warn!(%error, "folder drop failed");
                        }
                    }
                    Err(error) => {
                        complete_drop(data, intended, false);
                        tracing::warn!(%error, "cannot start folder drop");
                    }
                }
            }
            DropTarget::Fence { .. } | DropTarget::Desktop => {
                let result = shell.import_desktop_drop(paths, intended == DROPEFFECT_COPY);
                unsafe {
                    *effect = complete_drop(data, intended, result.is_ok());
                }
                match result {
                    Ok(ids) => with_ui(|ui| {
                        if let DropTarget::Fence { id, fingerprint } = &target {
                            let valid = ui
                                .model
                                .monitors
                                .get(fingerprint)
                                .map(|fs| fs.iter().any(|f| &f.id == id && f.portal_path.is_none()))
                                .unwrap_or(false);
                            if valid {
                                ui.model.assign_items(fingerprint, &ids, id, None);
                                ui.persist(false);
                                ui.update_regions();
                            }
                        }
                        ui.redraw_all();
                    })
                    .map(|_| ())
                    .unwrap_or(()),
                    Err(error) => tracing::warn!(%error, "desktop drop failed"),
                }
            }
            DropTarget::Rejected => {}
        }
        Ok(())
    }
}

/// 来源声明的是整批文件；任一条读取失败都拒收，不能把部分载荷回报成整体成功。
fn collect_drop_paths(count: u32, read: impl FnMut(u32) -> Option<String>) -> Vec<String> {
    (0..count)
        .map(read)
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

fn has_file_paths(data: &IDataObject) -> bool {
    unsafe { data.QueryGetData(&file_paths_format()) == S_OK }
}

fn file_paths_format() -> FORMATETC {
    FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

fn extract_paths(data: &IDataObject) -> Vec<String> {
    unsafe {
        let format = file_paths_format();
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let paths = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let hdrop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            collect_drop_paths(count, |index| {
                let length = DragQueryFileW(hdrop, index, None) as usize;
                if length == 0 {
                    return None;
                }
                let mut buffer = vec![0u16; length + 1];
                let copied = DragQueryFileW(hdrop, index, Some(&mut buffer)) as usize;
                if copied != length {
                    return None;
                }
                // 不用替换字符猜路径，否则可能操作另一个真实文件。
                String::from_utf16(&buffer[..copied]).ok()
            })
        } else {
            Vec::new()
        };
        ReleaseStgMedium(&mut medium);
        paths
    }
}

pub fn register(hwnd: isize) {
    unsafe {
        let target: IDropTarget = FenceDropTarget {
            hwnd,
            paths: std::cell::RefCell::new(Vec::new()),
            virtual_drop: std::cell::RefCell::new(None),
            drag_epoch: std::cell::Cell::new(0),
        }
        .into();
        if let Err(error) = RegisterDragDrop(HWND(hwnd as *mut _), &target) {
            tracing::warn!(%error, "RegisterDragDrop failed");
        }
    }
}

pub fn revoke(hwnd: isize) {
    unsafe {
        let _ = RevokeDragDrop(HWND(hwnd as *mut _));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_files_use_only_the_revalidated_destination() {
        let fence = DropTarget::Fence { id: "f".into(), fingerprint: "screen".into() };
        let portal = DropTarget::Portal { id: "p".into(), path: "portal".into() };
        assert_eq!(virtual_destination(&DropTarget::Desktop, Some("desktop")), Some("desktop".into()));
        assert_eq!(virtual_destination(&fence, Some("desktop")), Some("desktop".into()));
        assert_eq!(virtual_destination(&portal, Some("desktop")), Some("portal".into()));
        assert_eq!(virtual_destination(&DropTarget::Rejected, Some("desktop")), None);
        assert_eq!(virtual_destination(&DropTarget::Desktop, None), None);
    }

    #[test]
    fn incomplete_drop_payload_is_rejected_as_a_whole() {
        assert!(
            collect_drop_paths(3, |index| { (index != 1).then(|| format!("file-{index}")) })
                .is_empty()
        );
    }

    #[test]
    fn complete_drop_payload_preserves_every_path_and_order() {
        assert_eq!(
            collect_drop_paths(3, |index| Some(format!("file-{index}"))),
            ["file-0", "file-1", "file-2"]
        );
    }

    #[test]
    fn absent_target_is_desktop_only_when_point_is_really_blank() {
        assert_eq!(classify_target(None, false, 0), DropTarget::Rejected);
        assert_eq!(classify_target(None, true, 0), DropTarget::Desktop);
    }

    #[test]
    fn self_portal_drag_is_never_an_internal_target() {
        let fence = DropTarget::Fence {
            id: "f".into(),
            fingerprint: "screen".into(),
        };
        assert_eq!(classify_target(Some(fence), false, 2), DropTarget::Rejected);
        assert_eq!(classify_target(None, true, 2), DropTarget::Rejected);
    }

    #[test]
    fn desktop_source_cannot_enter_portal_or_fall_through_to_blank() {
        let portal = DropTarget::Portal {
            id: "p".into(),
            path: "D:\\target".into(),
        };
        assert_eq!(classify_target(Some(portal), true, 1), DropTarget::Rejected);
        assert_eq!(classify_target(None, true, 1), DropTarget::Rejected);
    }

    #[test]
    fn fresh_cross_volume_paths_choose_copy_after_hover_cache_is_cleared() {
        let fresh = vec!["C:\\source.txt".into()];
        let mut hover = fresh.clone();
        hover.clear();
        assert_eq!(
            portal_effect(
                &fresh,
                "D:\\target",
                None,
                DROPEFFECT_COPY | DROPEFFECT_MOVE,
                |_, _| false
            ),
            DROPEFFECT_COPY
        );
        assert_eq!(
            portal_effect(
                &hover,
                "D:\\target",
                None,
                DROPEFFECT_COPY | DROPEFFECT_MOVE,
                |_, _| false
            ),
            DROPEFFECT_NONE
        );
    }

    #[test]
    fn mixed_volumes_use_one_copy_decision_for_all_items() {
        let paths = vec!["same".into(), "other".into()];
        assert_eq!(
            portal_effect(
                &paths,
                "dest",
                None,
                DROPEFFECT_COPY | DROPEFFECT_MOVE,
                |path, _| path == "same"
            ),
            DROPEFFECT_COPY
        );
    }

    #[test]
    fn same_volume_defaults_to_move_but_ctrl_selects_copy() {
        let paths = vec!["same".into()];
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        assert_eq!(
            portal_effect(&paths, "dest", None, allowed, |_, _| true),
            DROPEFFECT_MOVE
        );
        assert_eq!(
            portal_effect(&paths, "dest", Some(true), allowed, |_, _| true),
            DROPEFFECT_COPY
        );
    }

    #[test]
    fn folder_menu_copy_only_source_cannot_request_a_move() {
        let intended = choose_effect(false, None, DROPEFFECT_COPY);
        assert_eq!(
            FolderDropChoice::from_command(2, intended),
            FolderDropChoice::Transfer(DROPEFFECT_COPY)
        );
    }

    #[test]
    fn folder_menu_preserves_explicit_copy_or_move() {
        let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        for (forced, expected) in [(true, DROPEFFECT_COPY), (false, DROPEFFECT_MOVE)] {
            let intended = choose_effect(false, Some(forced), allowed);
            assert_eq!(
                FolderDropChoice::from_command(2, intended),
                FolderDropChoice::Transfer(expected)
            );
        }
    }

    #[test]
    fn folder_menu_reference_and_cancel_are_not_transfers() {
        assert_eq!(
            FolderDropChoice::from_command(1, DROPEFFECT_MOVE),
            FolderDropChoice::Reference
        );
        assert_eq!(
            FolderDropChoice::from_command(0, DROPEFFECT_COPY),
            FolderDropChoice::Cancel
        );
    }

    #[test]
    fn folder_menu_cannot_transfer_an_effect_rejected_by_source() {
        let intended = choose_effect(false, Some(false), DROPEFFECT_COPY);
        assert_eq!(
            FolderDropChoice::from_command(2, intended),
            FolderDropChoice::Cancel
        );
    }

    #[test]
    fn explicit_effect_must_be_allowed_by_source() {
        assert_eq!(
            choose_effect(false, Some(false), DROPEFFECT_COPY),
            DROPEFFECT_NONE
        );
        assert_eq!(choose_effect(false, None, DROPEFFECT_COPY), DROPEFFECT_COPY);
        assert_eq!(
            choose_effect(true, Some(true), DROPEFFECT_MOVE),
            DROPEFFECT_NONE
        );
        assert_eq!(choose_effect(false, None, DROPEFFECT_NONE), DROPEFFECT_NONE);
    }
}
