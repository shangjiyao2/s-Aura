//! 系统桌面图标的隐藏/恢复（架构 §3.1，需求 P0-1 / R2）。
//!
//! 实现方式（FIX-002 后）：向 SHELLDLL_DefView 发送 WM_COMMAND 0x7402
//! （等价于桌面右键 → 查看 → 显示桌面图标），只切换图标可见性，
//! DefView 本身保持存活——桌面原生右键菜单、拖放行为不受影响；
//! 混合模式保留 Explorer 原版图标/文字，仅裁剪已归栏图标的显示区域。
//! 正常退出恢复原区域；异常退出后，下次启动根据窗口标记清理遗留裁剪。
//!
//! 幂等性：通过 DefView 的 SysListView32 子窗口可见性判断当前状态，
//! 只在需要时发送切换命令。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use parking_lot::Mutex;

use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, GetWindowRgn, SetWindowRgn, HGDIOBJ, HRGN, RGN_DIFF};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetPropW, GetShellWindow, GetWindowRect, IsWindow, IsWindowVisible,
    RemovePropW, SendMessageW, SetPropW, ShowWindow,
    SW_SHOW, WM_COMMAND,
};

/// "切换桌面图标显示"的 shell 命令 ID（桌面右键 → 查看 → 显示桌面图标）。
const TOGGLE_DESKTOP_ICONS: usize = 0x7402;

/// 接管是否处于激活状态（用于 Explorer 重启后的重接管判定）。
static ACTIVE: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);

type ScreenRect = (i32, i32, i32, i32);
struct NativeClip {
    hwnd: isize,
    bounds: ScreenRect,
    holes: Vec<ScreenRect>,
    original: Option<isize>,
    applied: bool,
}
static NATIVE_CLIP: OnceLock<Mutex<Option<NativeClip>>> = OnceLock::new();
const CLIP_MARKER: windows::core::PCWSTR = w!("sAuraNativeDesktopClip");
fn native_clip() -> &'static Mutex<Option<NativeClip>> { NATIVE_CLIP.get_or_init(|| Mutex::new(None)) }

struct Region(HRGN);
impl Drop for Region {
    fn drop(&mut self) { if !self.0.0.is_null() { unsafe { let _ = DeleteObject(HGDIOBJ(self.0.0)); } } }
}
impl Region {
    fn rect(rect: ScreenRect) -> Result<Self, String> {
        let region = unsafe { CreateRectRgn(rect.0, rect.1, rect.2, rect.3) };
        if region.0.is_null() { return Err("create native desktop region failed".into()); }
        Ok(Self(region))
    }
    fn release(mut self) -> HRGN { let region = self.0; self.0 = HRGN::default(); region }
}

fn clipped_region(bounds: ScreenRect, holes: &[ScreenRect], original: Option<isize>) -> Result<Region, String> {
    let region = Region::rect((0, 0, bounds.2 - bounds.0, bounds.3 - bounds.1))?;
    if let Some(original) = original {
        use windows::Win32::Graphics::Gdi::RGN_AND;
        if unsafe { CombineRgn(Some(region.0), Some(region.0), Some(HRGN(original as *mut _)), RGN_AND) }.0 == 0 {
            return Err("preserve native desktop region failed".into());
        }
    }
    for rect in holes {
        let hole = Region::rect((rect.0 - bounds.0, rect.1 - bounds.1, rect.2 - bounds.0, rect.3 - bounds.1))?;
        if unsafe { CombineRgn(Some(region.0), Some(region.0), Some(hole.0), RGN_DIFF) }.0 == 0 {
            return Err("clip assigned desktop icon failed".into());
        }
    }
    Ok(region)
}

fn desktop_listview() -> Result<HWND, String> {
    let defview = find_defview().ok_or("SHELLDLL_DefView not found")?;
    unsafe { FindWindowExW(Some(defview), None, w!("SysListView32"), None) }
        .map_err(|error| format!("SysListView32 not found: {error}"))
}

fn restore_clip(previous: Option<NativeClip>) {
    let target = previous.as_ref().map(|clip| HWND(clip.hwnd as *mut _)).or_else(|| desktop_listview().ok());
    if let Some(hwnd) = target { unsafe {
        if IsWindow(Some(hwnd)).as_bool() && !GetPropW(hwnd, CLIP_MARKER).is_invalid() {
            let original = previous.as_ref().and_then(|clip| clip.original).map(|raw| HRGN(raw as *mut _));
            if SetWindowRgn(hwnd, original, true) != 0 {
                let _ = RemovePropW(hwnd, CLIP_MARKER);
                return; // 原区域交还给 Windows，由系统释放。
            }
            tracing::warn!("restore original desktop region failed");
        }
    }}
    if let Some(raw) = previous.and_then(|clip| clip.original) { unsafe { let _ = DeleteObject(HGDIOBJ(raw as *mut _)); } }
}

fn restore_native_clip() {
    let mut state = native_clip().lock();
    let previous = state.take();
    restore_clip(previous);
}

/// 保留 Explorer 原版图标和文字，仅裁掉已归栏图标的原显示区域，不移动或删除项目。
pub(crate) fn show_native(mut holes: Vec<ScreenRect>) -> Result<(), String> {
    if STOPPING.load(Ordering::SeqCst) { return Ok(()); }
    let hwnd = desktop_listview()?;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(|error| error.to_string())?;
    let bounds = (rect.left, rect.top, rect.right, rect.bottom);
    holes.sort_unstable(); holes.dedup();
    let mut state = native_clip().lock();
    if STOPPING.load(Ordering::SeqCst) { return Ok(()); }
    if state.as_ref().is_some_and(|clip| clip.applied && clip.hwnd == hwnd.0 as isize && clip.bounds == bounds && clip.holes == holes) {
        // 裁剪未变化不代表 Explorer 仍可见；显隐必须独立确认。
        drop(state);
        set_icons_visible(true)?;
        ACTIVE.store(true, Ordering::SeqCst);
        return Ok(());
    }
    if state.as_ref().is_some_and(|clip| clip.hwnd != hwnd.0 as isize) {
        restore_clip(state.take());
    }
    if state.is_none() {
        unsafe {
            // 进程异常退出后标记仍随 Explorer 窗口存活，先清理本程序遗留的裁剪。
            if !GetPropW(hwnd, CLIP_MARKER).is_invalid() {
                if SetWindowRgn(hwnd, None, true) == 0 { return Err("clear stale desktop clip failed".into()); }
                let _ = RemovePropW(hwnd, CLIP_MARKER);
            }
        }
        let original = Region::rect((0, 0, 0, 0))?;
        let original = if unsafe { GetWindowRgn(hwnd, original.0) }.0 != 0 { Some(original.release().0 as isize) } else { None };
        *state = Some(NativeClip { hwnd: hwnd.0 as isize, bounds, holes: Vec::new(), original, applied: false });
    }
    let original = state.as_ref().and_then(|clip| clip.original);
    let region = clipped_region(bounds, &holes, original)?;
    unsafe {
        SetPropW(hwnd, CLIP_MARKER, Some(HANDLE(1usize as *mut _))).map_err(|error| error.to_string())?;
        if SetWindowRgn(hwnd, Some(region.0), true) == 0 { return Err("show native desktop icons failed".into()); }
        let _ = region.release();
    }
    if let Some(clip) = state.as_mut() { clip.bounds = bounds; clip.holes = holes; clip.applied = true; }
    drop(state);
    set_icons_visible(true)?;
    ACTIVE.store(true, Ordering::SeqCst);
    Ok(())
}

pub(crate) fn is_native() -> bool { native_clip().lock().is_some() }

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

/// 隐藏桌面图标，进入接管状态。
pub fn hide() -> Result<(), String> {
    if STOPPING.load(Ordering::SeqCst) { return Ok(()); }
    restore_native_clip();
    set_icons_visible(false)?;
    ACTIVE.store(true, Ordering::SeqCst);
    tracing::info!("desktop icons hidden (takeover active)");
    Ok(())
}

/// 恢复桌面图标，退出接管状态。失败也要清除接管标记（尽力恢复）。
pub fn show() {
    restore_native_clip();
    if let Err(e) = set_icons_visible(true) {
        tracing::warn!(error = %e, "restore desktop icons failed");
    } else {
        tracing::info!("desktop icons restored");
    }
    ACTIVE.store(false, Ordering::SeqCst);
}

/// 退出时先阻止排队的重绘/重接管，再恢复原桌面，避免恢复后立即被旧事件裁剪。
pub(crate) fn shutdown() {
    STOPPING.store(true, Ordering::SeqCst);
    show();
}

/// Explorer 重启（TaskbarCreated）后：新桌面默认显示图标，若接管中则重新隐藏。
pub fn reassert() {
    let holes = native_clip().lock().as_ref().map(|clip| clip.holes.clone());
    if let Some(holes) = holes {
        if let Err(error) = show_native(holes) { tracing::warn!(%error, "restore native desktop visibility failed"); }
        return;
    }
    if is_active() {
        if let Err(e) = set_icons_visible(false) {
            tracing::warn!(error = %e, "reassert takeover failed");
        } else {
            tracing::info!("takeover reasserted after explorer restart");
        }
    }
}

/// 幂等设置图标可见性：状态一致则不发送切换命令。
fn set_icons_visible(visible: bool) -> Result<(), String> {
    let defview = find_defview().ok_or("SHELLDLL_DefView not found")?;

    // 自修复：DefView 宿主窗口若被隐藏（历史版本 SW_HIDE 遗留或第三方工具所致），
    // 桌面右键菜单会整体失效，且子窗口可见性检测会被父窗口状态污染。
    // 无条件先恢复宿主显示（已显示时无副作用），再读取真实图标状态。
    unsafe {
        let _ = ShowWindow(defview, SW_SHOW);
    }

    let listview = unsafe {
        FindWindowExW(Some(defview), None, w!("SysListView32"), None)
    }
    .map_err(|e| format!("SysListView32 not found: {e}"))?;

    let currently_visible = unsafe { IsWindowVisible(listview) }.as_bool();
    if currently_visible != visible {
        unsafe {
            SendMessageW(
                defview,
                WM_COMMAND,
                Some(WPARAM(TOGGLE_DESKTOP_ICONS)),
                Some(LPARAM(0)),
            );
        }
    }
    Ok(())
}

/// 定位 SHELLDLL_DefView：先查 Progman 直接子窗口；
/// 动态壁纸（如 Wallpaper Engine）场景下它会被挪到某个顶层 WorkerW 下，需全量枚举。
pub(crate) fn find_defview() -> Option<HWND> {
    unsafe {
        let progman = GetShellWindow();
        if !progman.is_invalid() {
            if let Ok(dv) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
                if !dv.is_invalid() {
                    return Some(dv);
                }
            }
        }
        let mut found: isize = 0;
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut found as *mut isize as isize));
        if found != 0 {
            Some(HWND(found as *mut _))
        } else {
            None
        }
    }
}

unsafe extern "system" fn enum_proc(
    hwnd: HWND,
    lparam: LPARAM,
) -> windows::core::BOOL {
    let found = &mut *(lparam.0 as *mut isize);
    if let Ok(dv) = FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None) {
        if !dv.is_invalid() {
            *found = dv.0 as isize;
            return false.into(); // stop enumeration
        }
    }
    true.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::PtInRegion;

    #[test]
    fn native_clip_keeps_unassigned_icons_and_negative_monitor_coordinates() {
        let region = clipped_region((-1920, 0, 1920, 1080), &[(-1800, 60, -1700, 160), (100, 60, 200, 160)], None).unwrap();
        unsafe {
            assert!(!PtInRegion(region.0, 150, 100).as_bool());
            assert!(!PtInRegion(region.0, 2070, 100).as_bool());
            assert!(PtInRegion(region.0, 300, 100).as_bool());
            assert!(PtInRegion(region.0, 2500, 500).as_bool());
        }
    }

    #[test]
    fn native_clip_preserves_an_existing_window_region() {
        let original = Region::rect((0, 0, 400, 400)).unwrap();
        let region = clipped_region((100, 100, 1100, 1100), &[(150, 150, 200, 200)], Some(original.0.0 as isize)).unwrap();
        unsafe {
            assert!(!PtInRegion(region.0, 75, 75).as_bool());
            assert!(PtInRegion(region.0, 200, 200).as_bool());
            assert!(!PtInRegion(region.0, 500, 500).as_bool());
        }
    }

    #[test]
    fn restore_native_clip_returns_the_original_region_to_windows() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
        unsafe {
            let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), w!("native desktop restore test"), WS_POPUP,
                0, 0, 500, 500, None, None, None, None).unwrap();
            let original = Region::rect((0, 0, 300, 300)).unwrap();
            let region = clipped_region((0, 0, 500, 500), &[(50, 50, 100, 100)], Some(original.0.0 as isize)).unwrap();
            SetPropW(hwnd, CLIP_MARKER, Some(HANDLE(1usize as *mut _))).unwrap();
            assert_ne!(SetWindowRgn(hwnd, Some(region.0), true), 0);
            let _ = region.release();
            *native_clip().lock() = Some(NativeClip { hwnd: hwnd.0 as isize, bounds: (0, 0, 500, 500),
                holes: vec![(50, 50, 100, 100)], original: Some(original.release().0 as isize), applied: true });
            restore_native_clip();
            let restored = Region::rect((0, 0, 0, 0)).unwrap();
            assert_ne!(GetWindowRgn(hwnd, restored.0).0, 0);
            assert!(PtInRegion(restored.0, 75, 75).as_bool());
            assert!(PtInRegion(restored.0, 200, 200).as_bool());
            assert!(!PtInRegion(restored.0, 400, 400).as_bool());
            assert!(GetPropW(hwnd, CLIP_MARKER).is_invalid());
            DestroyWindow(hwnd).unwrap();
        }
    }
}
