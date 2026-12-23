# FIX-008: desktop-raise z-order guard in click_through.rs + wndproc flag checks
import sys

p = r'D:\AI\workspace\s-light-mg\src-tauri\src\desktop\click_through.rs'
s = open(p, encoding='utf-8').read()

def rep(old, new, path=None):
    global s
    if old not in s:
        print('MISS:', old[:70].replace('\n', '\\n'))
        sys.exit(1)
    s = s.replace(old, new)

rep('''use std::sync::OnceLock;''', '''use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;''')

rep('''static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();''',
'''static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
/// z 序守卫正在重排栅栏窗口（wndproc 此时不得强制 HWND_BOTTOM）
static ALLOW_RAISE: AtomicBool = AtomicBool::new(false);

pub fn raising() -> bool {
    ALLOW_RAISE.load(Ordering::SeqCst)
}''')

# install win event hook in hook_thread after mouse hook
rep('''    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) {
        Ok(_) => tracing::info!("low-level mouse hook installed"),
        Err(e) => tracing::error!(error = %e, "failed to install mouse hook"),
    }''', '''    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) {
        Ok(_) => tracing::info!("low-level mouse hook installed"),
        Err(e) => tracing::error!(error = %e, "failed to install mouse hook"),
    }

    // "显示桌面"会把桌面窗口组提到顶层，压住钉底的栅栏（FIX-008）。
    // 监听前台切换事件，桌面被提升时把栅栏重新插到桌面正上方。
    {
        use windows::Win32::UI::Accessibility::SetWinEventHook;
        const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
        const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
        let _ = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
    }''')

# append guard implementation at end of file
s += '''

// ---------- z 序守卫（FIX-008） ----------

unsafe extern "system" fn foreground_proc(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // 前台变化（含"显示桌面"）：延迟一拍等系统完成重排，再校正 z 序
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(180));
        fix_fence_zorder();
        // 双保险：显示桌面动画较慢的机器再补一次
        std::thread::sleep(std::time::Duration::from_millis(400));
        fix_fence_zorder();
    });
}

/// 若存在桌面类窗口（Progman/WorkerW）位于栅栏之上，把栅栏插到其正上方。
fn fix_fence_zorder() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindow, SetWindowPos, GW_HWNDPREV, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE,
    };
    let hwnds: Vec<isize> = entries().lock().iter().map(|e| e.hwnd).collect();
    for raw in hwnds {
        let hwnd = HWND(raw as *mut _);
        unsafe {
            // 向上遍历 z 序，找位于我们之上的最高桌面类窗口
            let mut cur = GetWindow(hwnd, GW_HWNDPREV).ok();
            let mut topmost_desktop: Option<HWND> = None;
            while let Some(c) = cur {
                if c.is_invalid() {
                    break;
                }
                let mut buf = [0u16; 32];
                let n = GetClassNameW(c, &mut buf);
                if n > 0 {
                    let class = String::from_utf16_lossy(&buf[..n as usize]);
                    if class == "Progman" || class == "WorkerW" {
                        topmost_desktop = Some(c);
                    }
                }
                cur = GetWindow(c, GW_HWNDPREV).ok();
            }
            let Some(desktop) = topmost_desktop else { continue };
            // 插到该桌面窗口正上方
            let above = GetWindow(desktop, GW_HWNDPREV).ok().filter(|h| !h.is_invalid());
            ALLOW_RAISE.store(true, Ordering::SeqCst);
            let insert_after = above.unwrap_or(HWND_TOP);
            let _ = SetWindowPos(
                hwnd,
                Some(insert_after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            ALLOW_RAISE.store(false, Ordering::SeqCst);
            tracing::debug!("fence z-order reasserted above desktop");
        }
    }
}
'''

open(p, 'w', encoding='utf-8').write(s)

# wndproc flag checks
p2 = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\mod.rs'
s2 = open(p2, encoding='utf-8').read()
old2 = '''        WM_WINDOWPOSCHANGING => {
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            wp.hwndInsertAfter = HWND_BOTTOM;
            wp.flags &= !SWP_NOZORDER;
            return LRESULT(0);
        }'''
new2 = '''        WM_WINDOWPOSCHANGING => {
            // z 序守卫重排期间放行（FIX-008），其余时刻强制钉底
            if !click_through::raising() {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags &= !SWP_NOZORDER;
            }
            return LRESULT(0);
        }'''
assert old2 in s2, 'MISS native wndproc'
s2 = s2.replace(old2, new2)
open(p2, 'w', encoding='utf-8').write(s2)

p3 = r'D:\AI\workspace\s-light-mg\src-tauri\src\desktop\window_layer.rs'
s3 = open(p3, encoding='utf-8').read()
old3 = '''        WM_WINDOWPOSCHANGING => {
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            wp.hwndInsertAfter = HWND_BOTTOM;
            wp.flags &= !SWP_NOZORDER;
        }'''
new3 = '''        WM_WINDOWPOSCHANGING => {
            if !super::click_through::raising() {
                let wp = &mut *(lparam.0 as *mut WINDOWPOS);
                wp.hwndInsertAfter = HWND_BOTTOM;
                wp.flags &= !SWP_NOZORDER;
            }
        }'''
assert old3 in s3, 'MISS webview subclass'
s3 = s3.replace(old3, new3)
open(p3, 'w', encoding='utf-8').write(s3)
print('FIX-008 applied')
