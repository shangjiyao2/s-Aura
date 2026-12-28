#![allow(dead_code)]
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
#[path = /* VISIBILITY_PATH */]
mod visibility;
use visibility::{DesktopMode, Visibility};

mod click_through {
    use super::*;
    #[derive(Clone, Copy)]
    pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }
    pub fn update_native_icon_regions(label: &str, rects: Vec<Rect>) {
        entries().lock().iter_mut().find(|e| e.label == label).unwrap().native_icons = rects;
    }
    pub fn update_regions(label: &str, rects: Vec<Rect>) {
        entries().lock().iter_mut().find(|e| e.label == label).unwrap().rects = rects;
    }
}
use click_through::Rect;
struct FenceEntry {
    label: String, origin: (i32, i32), size: (i32, i32), scale: f64,
    rects: Vec<Rect>, interactive: bool, native_icons: Vec<Rect>,
}
struct Entries(Mutex<Vec<FenceEntry>>);
impl Entries { fn lock(&self) -> std::sync::MutexGuard<'_, Vec<FenceEntry>> { self.0.lock().unwrap() } }
fn entries() -> &'static Entries {
    static ENTRIES: OnceLock<Entries> = OnceLock::new();
    ENTRIES.get_or_init(|| Entries(Mutex::new(Vec::new())))
}
/* DESKTOP_BLANK */
fn is_desktop_under_point(px: i32, _: i32) -> bool { px != 900 }
fn accepts_click(px: i32, py: i32) -> bool {
    /* CLICK_PREDICATE */
    on_desktop
}

struct Spec { label: String, x: i32, y: i32, w: i32, h: i32, scale: f32 }
struct Window { spec: Spec }
struct Model { auto_arrange: bool }
struct Cell { rect: (f32, f32, f32, f32) }
mod free_desktop {
    use super::*;
    // Known Explorer icon positions; extraction intentionally ignores visibility.
    pub fn cells(_: &(), _: &HashMap<String, ()>, _: impl Fn(&str) -> bool, bounds: (i32, i32, i32, i32), _: f32) -> Vec<Cell> {
        let rect = if bounds.0 < 0 { (80.0, 50.0, 40.0, 60.0) } else { (100.0, 100.0, 80.0, 80.0) };
        vec![Cell { rect }]
    }
}
struct Ui {
    visibility: Visibility, desktop_enabled: bool, onboarded: bool, ready: bool,
    windows: Vec<Window>, model: Model, desktop: (), items: HashMap<String, ()>,
}
impl Ui {
    fn desktop_ready(&self) -> bool { self.ready }
    fn should_show_windows(&self) -> bool {
        self.desktop_enabled && self.visibility.visible && (self.model.auto_arrange || !self.onboarded || self.desktop_ready())
    }
    /* INACTIVE_REGIONS */
}
fn setup(automatic: bool) -> Ui {
    let specs = [("primary", 0, 0, 1920, 1080, 1.0), ("secondary", -1920, 182, 1920, 1032, 1.5)];
    *entries().lock() = specs.iter().map(|(label, x, y, w, h, scale)| FenceEntry {
        label: (*label).into(), origin: (*x, *y), size: (*w, *h), scale: *scale as f64,
        rects: vec![Rect { x: 400.0, y: 100.0, w: 200.0, h: 300.0 }],
        interactive: false, native_icons: Vec::new(),
    }).collect();
    Ui { visibility: Visibility::default(), desktop_enabled: true, onboarded: true, ready: true,
        windows: specs.iter().map(|(label, x, y, w, h, scale)| Window { spec: Spec {
            label: (*label).into(), x: *x, y: *y, w: *w, h: *h, scale: *scale,
        }}).collect(), model: Model { auto_arrange: automatic }, desktop: (), items: HashMap::new() }
}
#[test]
fn clean_hide_allows_restoration_over_invisible_icons() {
    for automatic in [false, true] {
        let mut ui = setup(automatic);
        for _ in 0..50 {
            ui.visibility.toggle(false);
            ui.update_regions();
            assert!(accepts_click(120, 120), "invisible primary icon must not block restore");
            assert!(accepts_click(-1770, 280), "invisible 150% DPI secondary icon must not block restore");
            assert!(accepts_click(500, 200), "former fence area is blank after hiding");
            ui.visibility.toggle(false);
            assert!(ui.visibility.visible);
        }
    }
}
#[test]
fn tray_hide_still_excludes_visible_explorer_icons() {
    let mut ui = setup(false);
    ui.visibility.toggle(true);
    ui.update_regions();
    assert!(!accepts_click(120, 120));
    assert!(!accepts_click(-1770, 280));
    assert!(accepts_click(500, 200));
}
#[test]
fn stale_interactive_cache_does_not_block_blank_clicks() {
    setup(false);
    entries().lock()[0].interactive = true;
    assert!(accepts_click(700, 500), "actual blank geometry must win over delayed style cache");
    assert!(!accepts_click(500, 200), "visible fence remains excluded");
}
#[test]
fn foreign_windows_and_outside_monitors_never_toggle() {
    let mut ui = setup(false);
    ui.visibility.toggle(false);
    ui.update_regions();
    assert!(!accepts_click(900, 500));
    assert!(!accepts_click(1920, 500));
    assert!(!accepts_click(-1921, 500));
    assert!(!accepts_click(700, 1080));
}
#[test]
fn unready_desktop_preserves_visible_explorer_icon_exclusions() {
    let mut ui = setup(false);
    ui.ready = false;
    ui.update_regions();
    assert!(!accepts_click(120, 120));
    assert!(accepts_click(700, 500));
}
