#![allow(dead_code, non_snake_case, unused_variables)]
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::Instant;
#[path = /* VISIBILITY_PATH */]
mod visibility;
use visibility::Visibility;

extern crate self as tracing;
#[macro_export]
macro_rules! debug { ($($tokens:tt)*) => {} }
#[macro_export]
macro_rules! warn { ($($tokens:tt)*) => {} }
#[macro_export]
macro_rules! info { ($($tokens:tt)*) => {} }
thread_local! { static TIMERS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) }; }
fn clear_timers() { TIMERS.with(|timers| timers.borrow_mut().clear()); }
fn timers() -> Vec<(usize, u32)> { TIMERS.with(|timers| timers.borrow().clone()) }
struct HWND(*mut ());
const TIMER_ICONS: usize = 7;
mod windows { pub mod Win32 { pub mod UI { pub mod WindowsAndMessaging {
    pub unsafe fn SetTimer(_: Option<crate::HWND>, id: usize, delay: u32, _: Option<()>) {
        crate::TIMERS.with(|timers| timers.borrow_mut().push((id, delay)));
    }
} } } }
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

#[derive(Debug, Clone, PartialEq, Eq)]
struct IconRaw { w: u32, h: u32, bgra: Vec<u8> }
#[derive(Clone)]
struct Item { id: String, version: String }
struct Fence { id: String, view_mode: String, items: Vec<Item> }
struct Model { monitors: HashMap<String, Vec<Fence>> }
struct Spec { fingerprint: String, scale: f32 }
struct Window { spec: Spec, hwnd: isize }
struct Portal { items: Vec<Item> }
struct Surface { bitmaps: HashSet<String> }
impl Surface { fn retain_bitmaps(&mut self, keep: &HashSet<String>) { self.bitmaps.retain(|id| keep.contains(id)); } }
struct Renderer;
impl Renderer { fn invalidate_bitmaps(surface: &mut Surface, ids: &[String]) { for id in ids { surface.bitmaps.remove(id); } } }
mod render {
    pub struct Metrics { pub ch: f32, pub cols: usize }
    pub fn metrics_for_mode(_: f32, _: f32, _: &str) -> Metrics { Metrics { ch: 64.0, cols: 4 } }
}
mod icon_pipeline {
    use super::*;
    pub(super) const RAW_BYTE_LIMIT: usize = 32 * 1024 * 1024;
    pub(super) const RAW_ENTRY_LIMIT: usize = 512;
    pub(super) struct IconRequest { pub id: String, pub version: String, pub size: u32, pub epoch: u64, pub submitted: Instant }
    pub(super) struct IconCompletion { pub request: IconRequest, pub result: Result<IconRaw, String> }
    #[derive(Default)]
    pub(super) struct IconPipeline { pub submitted: RefCell<Vec<IconRequest>> }
    impl IconPipeline { pub fn submit(&self, request: IconRequest) -> bool { self.submitted.borrow_mut().push(request); true } }
    /* PRODUCTION_TRIM */
}
use icon_pipeline::{IconPipeline, IconRequest, IconCompletion};
struct Ui {
    visibility: Visibility, desktop_enabled: bool, windows: Vec<Window>, model: Model,
    icon_logical: f32, scroll: HashMap<String, f32>, icons: HashMap<String, IconRaw>,
    icon_touched: HashMap<String, Instant>, icon_versions: HashMap<String, (String, u32)>,
    icon_pending: HashMap<String, (String, u64, u32)>, icon_wanted: HashMap<String, (String, u32)>,
    icon_failures: HashMap<String, (Instant, u8)>, surfaces: HashMap<isize, Surface>,
    icon_epoch: u64, icon_pipeline: IconPipeline, items: HashMap<String, Item>, portal: HashMap<String, Portal>,
}
impl Ui {
    fn display_geometry(&self, _: &Fence) -> ((f32, f32, f32, f32), bool) { ((0.0, 0.0, 320.0, 320.0), false) }
    fn item_viewport(&self, _: isize, rect: (f32, f32, f32, f32), _: bool) -> Option<(f32, f32, f32, f32)> { Some(rect) }
    fn display_items<'a>(&self, fence: &'a Fence) -> Vec<&'a Item> { fence.items.iter().collect() }
    /* PRODUCTION_METHODS */
}
fn ui() -> Ui {
    let items: Vec<_> = (0..24).map(|id| Item { id: id.to_string(), version: "1".into() }).collect();
    let icons = items.iter().map(|item| (item.id.clone(), IconRaw { w: 48, h: 48, bgra: vec![255; 48 * 48 * 4] })).collect();
    let versions = items.iter().map(|item| (item.id.clone(), (item.version.clone(), 48))).collect();
    let bitmaps = items.iter().map(|item| item.id.clone()).collect();
    Ui { visibility: Visibility::default(), desktop_enabled: true,
        windows: vec![Window { spec: Spec { fingerprint: "primary".into(), scale: 1.0 }, hwnd: 1 }],
        items: items.iter().map(|item| (item.id.clone(), item.clone())).collect(),
        model: Model { monitors: HashMap::from([("primary".into(), vec![Fence { id: "f".into(), view_mode: "icons".into(), items }])]) },
        icon_logical: 48.0, scroll: HashMap::new(), icons, icon_versions: versions,
        icon_wanted: HashMap::new(), icon_pending: HashMap::new(), icon_touched: HashMap::new(), icon_failures: HashMap::new(),
        surfaces: HashMap::from([(1, Surface { bitmaps })]), icon_epoch: 1, icon_pipeline: IconPipeline::default(), portal: HashMap::new() }
}
#[test]
fn production_fetch_preserves_raw_gpu_and_identity_through_fifty_hide_show_cycles() {
    let mut ui = ui();
    ui.fetch_missing_icons();
    let icons = ui.icons.clone();
    let wanted = ui.icon_wanted.clone();
    let bitmaps = ui.surfaces[&1].bitmaps.clone();
    for _ in 0..50 {
        ui.visibility.toggle(false);
        for _ in 0..5 { ui.fetch_missing_icons(); }
        assert!(ui.icons == icons, "hidden frames must not discard extracted pixels");
        assert_eq!(ui.icon_wanted, wanted, "pending completion identity remains valid while hidden");
        assert_eq!(ui.surfaces[&1].bitmaps, bitmaps, "hidden frames must not evict GPU images");
        ui.visibility.toggle(false);
        ui.fetch_missing_icons();
        assert!(ui.icons == icons, "restoration preserves extracted pixels");
        assert!(ui.icon_pipeline.submitted.borrow().is_empty(), "restoration reuses the existing images");
    }
}
#[test]
fn production_accept_keeps_hidden_inflight_results_and_rejects_replaced_sources() {
    let mut ui = ui();
    ui.icons.remove("0"); ui.icon_versions.remove("0");
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().unwrap();
    ui.visibility.toggle(false); ui.fetch_missing_icons();
    assert!(ui.icon_pending.contains_key("0"));
    ui.accept_icon(IconCompletion { request, result: Ok(IconRaw { w: 48, h: 48, bgra: vec![128; 48 * 48 * 4] }) });
    assert!(ui.icons.contains_key("0") && !ui.icon_pending.contains_key("0"));
    ui.visibility.toggle(false); ui.fetch_missing_icons();
    assert!(ui.icon_pipeline.submitted.borrow().is_empty());
    ui.items.get_mut("0").unwrap().version = "replacement".into();
    ui.accept_icon(IconCompletion { request: IconRequest { id: "0".into(), version: "1".into(), size: 48, epoch: 1, submitted: Instant::now() },
        result: Ok(IconRaw { w: 1, h: 1, bgra: vec![0; 4] }) });
    assert_eq!(ui.icons["0"].w, 48, "late old-version pixels cannot replace current content");
}
#[test]
fn production_hidden_completions_stay_within_the_raw_byte_budget() {
    let mut ui = ui(); ui.visibility.toggle(false);
    for id in 0..140 {
        let id = format!("large-{id}");
        ui.items.insert(id.clone(), Item { id: id.clone(), version: "1".into() });
        ui.icon_wanted.insert(id.clone(), ("1".into(), 256));
        ui.accept_icon(IconCompletion { request: IconRequest { id, version: "1".into(), size: 256, epoch: 1, submitted: Instant::now() },
            result: Ok(IconRaw { w: 256, h: 256, bgra: vec![128; 256 * 256 * 4] }) });
        assert!(ui.icons.values().map(|icon| icon.bgra.len()).sum::<usize>() <= 32 * 1024 * 1024);
        assert!(ui.icon_versions.keys().all(|id| ui.icons.contains_key(id)));
    }
}

fn missing_icon_ui() -> (Ui, IconRequest) {
    clear_timers();
    let mut ui = ui();
    ui.icons.remove("0"); ui.icon_versions.remove("0");
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().expect("missing icon must be requested");
    assert_eq!(request.id, "0");
    (ui, request)
}
fn expire_failure_cooldown(ui: &mut Ui, key: &str) {
    ui.icon_failures.get_mut(key).expect("failure must be recorded").0 = Instant::now() - std::time::Duration::from_secs(33);
}
fn fail(ui: &mut Ui, request: IconRequest) {
    ui.accept_icon(IconCompletion { request, result: Err("icon request expired".into()) });
}
#[test]
fn production_two_failures_retry_after_cooldown_instead_of_permanent_placeholder() {
    let (mut ui, request) = missing_icon_ui();
    let key = "0|1|48";
    fail(&mut ui, request);
    expire_failure_cooldown(&mut ui, key);
    ui.fetch_missing_icons();
    let retry = ui.icon_pipeline.submitted.borrow_mut().pop().expect("first failure must recover");
    fail(&mut ui, retry);
    assert_eq!(ui.icon_failures[key].1, 2);
    expire_failure_cooldown(&mut ui, key);
    ui.fetch_missing_icons();
    let retry = ui.icon_pipeline.submitted.borrow_mut().pop().expect("two temporary failures must not permanently suppress an icon");
    assert_eq!(retry.id, "0");
    assert!(ui.icon_pending.contains_key("0"));
}
#[test]
fn production_cooldown_keeps_requests_bounded_and_schedules_automatic_recovery() {
    let (mut ui, request) = missing_icon_ui();
    fail(&mut ui, request);
    clear_timers();
    for _ in 0..20 { ui.fetch_missing_icons(); }
    assert!(ui.icon_pipeline.submitted.borrow().is_empty(), "repaint must not bypass retry cooldown");
    assert!(!ui.icon_pending.contains_key("0"));
    assert!(timers().iter().any(|(id, delay)| *id == TIMER_ICONS && *delay > 0 && *delay <= 32000),
        "a missing icon needs a timer even when no further redraw event occurs");
}
#[test]
fn production_success_resets_failures_and_evicted_icons_can_recover_again() {
    let (mut ui, request) = missing_icon_ui();
    let key = "0|1|48";
    fail(&mut ui, request);
    expire_failure_cooldown(&mut ui, key);
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().unwrap();
    ui.accept_icon(IconCompletion { request, result: Ok(IconRaw { w: 48, h: 48, bgra: vec![255; 48 * 48 * 4] }) });
    assert!(!ui.icon_failures.contains_key(key), "successful extraction must clear failure history for this version and size");
    ui.icons.remove("0"); ui.icon_versions.remove("0");
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().expect("evicted image must be requested again");
    fail(&mut ui, request);
    assert_eq!(ui.icon_failures[key].1, 1, "new failures must start a fresh cooldown");
    expire_failure_cooldown(&mut ui, key);
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().unwrap();
    ui.accept_icon(IconCompletion { request, result: Ok(IconRaw { w: 48, h: 48, bgra: vec![128; 48 * 48 * 4] }) });
    assert!(ui.icons.contains_key("0"));
    assert!(!ui.icon_failures.contains_key(key));
}
#[test]
fn production_long_failure_history_saturates_and_still_recovers() {
    let (mut ui, request) = missing_icon_ui();
    let key = "0|1|48";
    ui.icon_failures.insert(key.into(), (Instant::now(), u8::MAX));
    fail(&mut ui, request);
    assert_eq!(ui.icon_failures[key].1, u8::MAX, "failure count must saturate rather than overflow");
    expire_failure_cooldown(&mut ui, key);
    ui.fetch_missing_icons();
    assert!(ui.icon_pipeline.submitted.borrow_mut().pop().is_some(), "a long failure history must remain retryable");
}
#[test]
fn production_hidden_failures_wait_until_shown_then_retry() {
    let (mut ui, request) = missing_icon_ui();
    ui.visibility.toggle(false);
    clear_timers();
    fail(&mut ui, request);
    assert!(timers().is_empty(), "hidden extraction failures must not schedule repeated wakeups");
    expire_failure_cooldown(&mut ui, "0|1|48");
    ui.fetch_missing_icons();
    assert!(ui.icon_pipeline.submitted.borrow().is_empty(), "hidden windows must not submit retries");
    ui.visibility.toggle(false);
    ui.fetch_missing_icons();
    let request = ui.icon_pipeline.submitted.borrow_mut().pop().expect("restoration must resume expired retries");
    ui.accept_icon(IconCompletion { request, result: Ok(IconRaw { w: 48, h: 48, bgra: vec![255; 48 * 48 * 4] }) });
    assert!(ui.icons.contains_key("0"));
}
#[test]
fn production_late_failure_does_not_poison_new_epoch_requests() {
    let (mut ui, stale) = missing_icon_ui();
    ui.icon_epoch += 1; ui.icon_pending.clear();
    ui.fetch_missing_icons();
    let current = ui.icon_pipeline.submitted.borrow_mut().pop().unwrap();
    let pending = ui.icon_pending["0"].clone();
    fail(&mut ui, stale);
    assert!(ui.icon_failures.is_empty(), "obsolete extraction failure must not affect the active epoch");
    assert_eq!(ui.icon_pending["0"], pending);
    ui.accept_icon(IconCompletion { request: current, result: Ok(IconRaw { w: 48, h: 48, bgra: vec![255; 48 * 48 * 4] }) });
    assert!(ui.icons.contains_key("0"));
    assert!(!ui.icon_pending.contains_key("0"));
}
