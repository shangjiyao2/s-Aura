# v0.3: animations + double-click toggle + acrylic blur wiring
import sys

def patch(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        if old not in s:
            print('MISS in', path, ':', old[:70].replace('\n', '\\n'))
            sys.exit(1)
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8').write(s)
    print(path, 'ok')

# ---------- native/mod.rs ----------
p = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\mod.rs'
patch(p, [
# module
('''mod dragdrop;
mod model;
mod render;''', '''mod blur;
mod dragdrop;
mod model;
mod render;'''),
# timer const
('''const TIMER_TOAST: usize = 2;''', '''const TIMER_TOAST: usize = 2;
const TIMER_ANIM: usize = 3;
const FLY_MS: f32 = 240.0;
const COLLAPSE_MS: f32 = 180.0;'''),
# event variant
('''    /// 显示器拓扑变化（WM_DISPLAYCHANGE 去抖后）
    Monitors,
}''', '''    /// 显示器拓扑变化（WM_DISPLAYCHANGE 去抖后）
    Monitors,
    /// 全局显隐（托盘/双击桌面）
    Visible(bool),
}'''),
# Ui fields
('''    events: Receiver<NativeEvent>,
    icon_px: u32,
    icon_logical: f32,
    ext_drop: Option<String>,
}''', '''    events: Receiver<NativeEvent>,
    icon_px: u32,
    icon_logical: f32,
    ext_drop: Option<String>,
    reduced_motion: bool,
    fly_in: HashMap<String, Instant>,
    collapse_anim: HashMap<String, (Instant, f32, f32)>,
    /// fence_id → (背板 hwnd, 上次物理矩形)
    blurs: HashMap<String, (isize, (i32, i32, i32, i32))>,
    visible: bool,
}'''),
('''            icon_px,
            icon_logical,
            ext_drop: None,
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));''', '''            icon_px,
            icon_logical,
            ext_drop: None,
            reduced_motion: settings.reduced_motion,
            fly_in: HashMap::new(),
            collapse_anim: HashMap::new(),
            blurs: HashMap::new(),
            visible: true,
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));'''),
# redraw: animated rect + collapsed + item anim + blur sync
('''        let mut fence_draws = Vec::new();
        for f in &fences {
            let rect = self.model.fence_rect(f);
            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);''', '''        let mut fence_draws = Vec::new();
        let now = Instant::now();
        for f in &fences {
            let mut rect = self.model.fence_rect(f);
            let mut collapsed = f.collapsed;
            if let Some((t0, from, to)) = self.collapse_anim.get(&f.id) {
                let e = ((now - *t0).as_millis() as f32 / COLLAPSE_MS).clamp(0.0, 1.0);
                let e = 1.0 - (1.0 - e) * (1.0 - e); // ease-out
                rect.3 = from + (to - from) * e;
                if e < 1.0 {
                    collapsed = false; // 动画期间继续绘制内容，由高度裁剪
                }
            }
            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);'''),
('''                .map(|it| render::ItemDraw {
                    id: &it.id,
                    name: &it.display_name,
                    icon: self.icons.get(&it.id),''', '''                .map(|it| render::ItemDraw {
                    anim: self
                        .fly_in
                        .get(&it.id)
                        .map(|t0| {
                            ((now - *t0).as_millis() as f32 / FLY_MS).clamp(0.0, 1.0)
                        })
                        .unwrap_or(1.0),
                    id: &it.id,
                    name: &it.display_name,
                    icon: self.icons.get(&it.id),'''),
('''            fence_draws.push(render::FenceDraw {
                rect,
                title: &f.title,
                collapsed: f.collapsed,
                scroll,''', '''            fence_draws.push(render::FenceDraw {
                rect,
                title: &f.title,
                collapsed,
                scroll,'''),
('''        if let Some(surface) = self.surfaces.get_mut(&hwnd) {
            if let Err(e) = self.renderer.draw(surface, HWND(hwnd as *mut _), &view) {
                tracing::error!(error = %e, "native draw failed");
            }
        }
    }''', '''        if let Some(surface) = self.surfaces.get_mut(&hwnd) {
            if let Err(e) = self.renderer.draw(surface, HWND(hwnd as *mut _), &view) {
                tracing::error!(error = %e, "native draw failed");
            }
        }
        self.sync_blurs(hwnd);
    }

    /// 亚克力背板同步（真毛玻璃）：毛玻璃模式下每栅栏一块，跟随矩形。
    fn sync_blurs(&mut self, hwnd: isize) {
        let acrylic = !self.style.solid && self.visible;
        let Some(win) = self.windows.iter().find(|w| w.hwnd == hwnd) else { return };
        let scale = win.spec.scale;
        let (wx, wy) = (win.spec.x, win.spec.y);
        let fences = self
            .model
            .monitors
            .get(&win.spec.fingerprint)
            .cloned()
            .unwrap_or_default();
        let now = Instant::now();
        let mut live: std::collections::HashSet<String> = std::collections::HashSet::new();
        if acrylic {
            for f in &fences {
                live.insert(f.id.clone());
                let mut r = self.model.fence_rect(f);
                if let Some((t0, from, to)) = self.collapse_anim.get(&f.id) {
                    let e = ((now - *t0).as_millis() as f32 / COLLAPSE_MS).clamp(0.0, 1.0);
                    let e = 1.0 - (1.0 - e) * (1.0 - e);
                    r.3 = from + (to - from) * e;
                }
                let phys = (
                    wx + (r.0 * scale) as i32,
                    wy + (r.1 * scale) as i32,
                    (r.2 * scale) as i32,
                    (r.3 * scale) as i32,
                );
                match self.blurs.get(&f.id) {
                    Some((b, last)) if *last == phys => {
                        let _ = b;
                    }
                    Some((b, _)) => {
                        blur::set_pos(*b, hwnd, phys.0, phys.1, phys.2, phys.3);
                        self.blurs.insert(f.id.clone(), (*b, phys));
                    }
                    None => {
                        if let Some(b) = blur::create(hwnd) {
                            blur::set_pos(b, hwnd, phys.0, phys.1, phys.2, phys.3);
                            self.blurs.insert(f.id.clone(), (b, phys));
                        }
                    }
                }
            }
        }
        let stale: Vec<String> = self
            .blurs
            .keys()
            .filter(|id| !live.contains(*id))
            .cloned()
            .collect();
        for id in stale {
            if let Some((b, _)) = self.blurs.remove(&id) {
                blur::destroy(b);
            }
        }
    }

    /// 折叠/展开（带高度动画）。
    fn toggle_collapse_animated(&mut self, fp: &str, fence_id: &str, hwnd: isize) {
        let from = self
            .model
            .monitors
            .get(fp)
            .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
            .map(|f| self.model.fence_rect(f).3);
        self.model.toggle_collapse(fp, fence_id);
        if !self.reduced_motion {
            let to = self
                .model
                .monitors
                .get(fp)
                .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
                .map(|f| self.model.fence_rect(f).3);
            if let (Some(from), Some(to)) = (from, to) {
                self.collapse_anim
                    .insert(fence_id.to_string(), (Instant::now(), from, to));
                self.start_anim_timer(hwnd);
            }
        }
        self.persist(false);
        self.update_regions();
        self.redraw(hwnd);
    }

    fn start_anim_timer(&self, hwnd: isize) {
        unsafe {
            SetTimer(Some(HWND(hwnd as *mut _)), TIMER_ANIM, 16, None);
        }
    }

    /// 动画滴答：清理已完成项；全部结束后停表。返回是否仍有动画。
    fn anim_tick(&mut self) -> bool {
        let now = Instant::now();
        self.fly_in
            .retain(|_, t0| (now - *t0).as_millis() as f32 <= FLY_MS);
        self.collapse_anim
            .retain(|_, (t0, _, _)| (now - *t0).as_millis() as f32 <= COLLAPSE_MS);
        self.redraw_all();
        !(self.fly_in.is_empty() && self.collapse_anim.is_empty())
    }'''),
# refresh_items: fly-in for added
('''        let removed: Vec<String> = self
            .items
            .keys()
            .filter(|id| !next.contains_key(*id))
            .cloned()
            .collect();
        self.items = next;
        self.fetch_missing_icons();''', '''        let removed: Vec<String> = self
            .items
            .keys()
            .filter(|id| !next.contains_key(*id))
            .cloned()
            .collect();
        let added: Vec<String> = next
            .keys()
            .filter(|id| !self.items.contains_key(*id))
            .cloned()
            .collect();
        self.items = next;
        self.fetch_missing_icons();
        if !self.reduced_motion && !added.is_empty() {
            let now = Instant::now();
            for id in added {
                self.fly_in.insert(id, now);
            }
            if let Some(first) = self.windows.first() {
                let h = first.hwnd;
                self.start_anim_timer(h);
            }
        }'''),
# settings event: reduced_motion
('''                    self.snap_grid = s.snap_grid;
                    self.model.lang = effective_lang(&s.language);
                    let new_icon = icon_size_of(&s.icon_size);''', '''                    self.snap_grid = s.snap_grid;
                    self.reduced_motion = s.reduced_motion;
                    self.model.lang = effective_lang(&s.language);
                    let new_icon = icon_size_of(&s.icon_size);'''),
# Visible event
('''                NativeEvent::Monitors => {
                    self.rebuild();
                    layout_changed = false;
                }''', '''                NativeEvent::Monitors => {
                    self.rebuild();
                    layout_changed = false;
                }
                NativeEvent::Visible(v) => {
                    self.visible = v;
                    for w in &self.windows {
                        unsafe {
                            let _ = ShowWindow(
                                HWND(w.hwnd as *mut _),
                                if v {
                                    SW_SHOWNOACTIVATE
                                } else {
                                    windows::Win32::UI::WindowsAndMessaging::SW_HIDE
                                },
                            );
                        }
                    }
                    for (b, _) in self.blurs.values() {
                        blur::set_visible(*b, v);
                    }
                }'''),
# rebuild: destroy blurs
('''        self.windows.clear();
        self.surfaces.clear();
        click_through::clear_windows();''', '''        self.windows.clear();
        self.surfaces.clear();
        for (b, _) in self.blurs.values() {
            blur::destroy(*b);
        }
        self.blurs.clear();
        click_through::clear_windows();'''),
# dblclick collapse → animated
('''                Some((1, fence_id)) => {
                    with_ui(|ui| {
                        let fp = ui.fingerprint_of(h);
                        if let Some(fp) = fp {
                            ui.model.toggle_collapse(&fp, &fence_id);
                            ui.persist(false);
                            ui.update_regions();
                            ui.redraw(h);
                        }
                    });
                }''', '''                Some((1, fence_id)) => {
                    with_ui(|ui| {
                        let fp = ui.fingerprint_of(h);
                        if let Some(fp) = fp {
                            ui.toggle_collapse_animated(&fp, &fence_id, h);
                        }
                    });
                }'''),
# menu collapse → animated
('''            2 => {
                with_ui(|ui| {
                    ui.model.toggle_collapse(&fp, &fence_id);
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw_all();
                });
            }''', '''            2 => {
                with_ui(|ui| {
                    ui.toggle_collapse_animated(&fp, &fence_id, hwnd);
                });
            }'''),
# timer arm
('''            if wparam.0 == TIMER_TOAST {''', '''            if wparam.0 == TIMER_ANIM {
                let live = with_ui(|ui| ui.anim_tick()).unwrap_or(false);
                if !live {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_TOAST {'''),
])

# ---------- render.rs: item anim ----------
p = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\render.rs'
patch(p, [
('''pub struct ItemDraw<'a> {
    pub id: &'a str,''', '''pub struct ItemDraw<'a> {
    /// 飞入动画进度 0..1（1=无动画）
    pub anim: f32,
    pub id: &'a str,'''),
('''                        let ix = cx + (cw - icon_sz) / 2.0;
                        let dest = D2D_RECT_F {
                            left: ix,
                            top: cy + 4.0,
                            right: ix + icon_sz,
                            bottom: cy + 4.0 + icon_sz,
                        };
                        t.DrawBitmap(
                            &*bmp,
                            Some(&dest),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );''', '''                        let e = item.anim;
                        let sz = icon_sz * (0.4 + 0.6 * e);
                        let ix = cx + (cw - sz) / 2.0;
                        let iy = cy + 4.0 + (icon_sz - sz) / 2.0;
                        let dest = D2D_RECT_F {
                            left: ix,
                            top: iy,
                            right: ix + sz,
                            bottom: iy + sz,
                        };
                        t.DrawBitmap(
                            &*bmp,
                            Some(&dest),
                            e,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );'''),
])

# ---------- click_through.rs: desktop double-click toggle ----------
p = r'D:\AI\workspace\s-light-mg\src-tauri\src\desktop\click_through.rs'
patch(p, [
('''            WM_MOUSEMOVE => {
                on_mouse_move(px, py);
                on_rdrag_move(px, py);
            }''', '''            WM_MOUSEMOVE => {
                on_mouse_move(px, py);
                on_rdrag_move(px, py);
            }
            WM_LBUTTONDOWN => on_desktop_lbutton(px, py),'''),
('''/// 桌面空白处（穿透区且下方是桌面窗口）右键按下 → 记录潜在画框起点。''', '''/// 双击桌面空白处 → 全局显隐栅栏（v0.3 P1-1）。
fn on_desktop_lbutton(px: i32, py: i32) {
    use std::time::Instant;
    static LAST: OnceLock<Mutex<Option<(Instant, i32, i32)>>> = OnceLock::new();
    // 仅当点击落在穿透区且下方是桌面窗口
    let on_desktop = {
        let es = entries().lock();
        es.iter().any(|e| {
            px >= e.origin.0
                && px < e.origin.0 + e.size.0
                && py >= e.origin.1
                && py < e.origin.1 + e.size.1
                && !e.interactive
        })
    } && is_desktop_under_point(px, py);
    let last = LAST.get_or_init(|| Mutex::new(None));
    if !on_desktop {
        *last.lock() = None;
        return;
    }
    let now = Instant::now();
    let dbl_ms =
        unsafe { windows::Win32::UI::WindowsAndMessaging::GetDoubleClickTime() } as u128;
    let mut guard = last.lock();
    let is_double = guard
        .map(|(t, lx, ly)| {
            (now - t).as_millis() <= dbl_ms && (px - lx).abs() <= 6 && (py - ly).abs() <= 6
        })
        .unwrap_or(false);
    if is_double {
        *guard = None;
        drop(guard);
        // 钩子回调内禁止重活：派发到独立线程执行显隐
        if let Some(app) = APP.get() {
            let app = app.clone();
            std::thread::spawn(move || crate::tray::toggle_fences(&app));
        }
    } else {
        *guard = Some((now, px, py));
    }
}

/// 桌面空白处（穿透区且下方是桌面窗口）右键按下 → 记录潜在画框起点。'''),
('''    WINDOW_EX_STYLE, WINDOW_STYLE, WM_DISPLAYCHANGE, WM_MOUSEMOVE, WM_RBUTTONDOWN,
    WM_RBUTTONUP, WNDCLASSW,
};''', '''    WINDOW_EX_STYLE, WINDOW_STYLE, WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSW,
};'''),
])

# ---------- tray.rs: notify native on toggle ----------
p = r'D:\AI\workspace\s-light-mg\src-tauri\src\tray.rs'
patch(p, [
('''/// 全局显隐所有栅栏（UI 规范 3.6）：隐藏时临时恢复系统图标。
pub fn toggle_fences(app: &AppHandle) {
    let visible = FENCES_VISIBLE.load(Ordering::SeqCst);''', '''/// 全局显隐所有栅栏（UI 规范 3.6）：隐藏时临时恢复系统图标。
pub fn toggle_fences(app: &AppHandle) {
    let visible = FENCES_VISIBLE.load(Ordering::SeqCst);
    crate::native::notify(crate::native::NativeEvent::Visible(!visible));'''),
])

print('ALL OK')
