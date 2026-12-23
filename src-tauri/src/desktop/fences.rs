//! 每显示器创建一个全屏透明栅栏层窗口（架构 §2 已确认方案）。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;

use parking_lot::Mutex;
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use super::{click_through, icons_layer, window_layer};
use crate::config::MonitorInfo;

/// label → 显示器信息（供 get_window_monitor 查询）。
/// 准备期间包含完整的新旧两代；所有新页面就绪后一次性切换为新代。
pub struct FenceWindows(pub Mutex<Vec<(String, MonitorInfo)>>);

static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);
static PENDING: Mutex<Option<PendingRebuild>> = Mutex::new(None);
static PREPARING: Mutex<()> = Mutex::new(());
static LAYOUT_WRITERS: OnceLock<Mutex<LayoutWriters>> = OnceLock::new();
static RESTORE_TAKEOVER: AtomicBool = AtomicBool::new(false);
const STAGING_FRAGMENT: &str = "saura-fence-staging";
const READY_TIMEOUT_SECS: u64 = 30;

struct PreparedWindow {
    window: WebviewWindow,
    info: MonitorInfo,
    hwnd: isize,
    rects: Vec<click_through::Rect>,
}

struct PendingRebuild {
    app: AppHandle,
    readiness: Readiness,
    old_mapping: Vec<(String, MonitorInfo)>,
    windows: Vec<PreparedWindow>,
}

/// 独立于 PENDING/窗口存活状态的唯一布局写入准入表，默认拒绝所有 WebView。
/// 取走或释放 PENDING 绝不能自动恢复旧代写权限；失败后只允许全新页面重新读配置。
#[derive(Default)]
struct LayoutWriters {
    accepted: HashSet<String>,
}

impl LayoutWriters {
    fn accepts(&self, label: &str) -> bool {
        self.accepted.contains(label)
    }

    fn replace(&mut self, labels: HashSet<String>) -> HashSet<String> {
        std::mem::replace(&mut self.accepted, labels)
    }

    fn abandon(&mut self) {
        self.accepted.clear();
    }
}

fn layout_writers() -> &'static Mutex<LayoutWriters> {
    LAYOUT_WRITERS.get_or_init(|| Mutex::new(LayoutWriters::default()))
}

/// 锁顺序固定为 writer barrier → layout。commit 中只允许同步配置操作，不能调用窗口/COM。
fn authorized_write<T>(
    writers: &Mutex<LayoutWriters>,
    label: &str,
    commit: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let guard = writers.lock();
    if !guard.accepts(label) {
        return Err("fence window is no longer an active layout writer".into());
    }
    // guard 覆盖校验、落盘和内存提交，切换必须等已授权的提交完整结束。
    commit()
}

/// IPC 使用注入的窗口身份；所有窗口/显示器查询必须放在取得此 lease 之前。
/// 不从 label 前缀、映射或 PENDING 缺省状态猜测权限，未知/退役页一律拒绝。
pub fn with_layout_write<T>(
    label: &str,
    commit: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    authorized_write(layout_writers(), label, commit)
}

/// 与 HWND 无关的就绪屏障：忽略旧 label，重复上报只派发一次切换。
struct Readiness {
    generation: u64,
    labels: HashSet<String>,
    ready: HashSet<String>,
    queued: bool,
}

impl Readiness {
    fn new(generation: u64, labels: impl IntoIterator<Item = String>) -> Self {
        Self {
            generation,
            labels: labels.into_iter().collect(),
            ready: HashSet::new(),
            queued: false,
        }
    }

    fn report(&mut self, label: &str) -> bool {
        if !self.labels.contains(label) {
            return false;
        }
        self.ready.insert(label.to_string());
        if !self.queued && self.complete(self.generation) {
            self.queued = true;
            return true;
        }
        false
    }

    fn complete(&self, generation: u64) -> bool {
        self.generation == generation && !self.labels.is_empty() && self.ready == self.labels
    }
}

fn reserve_generation(counter: &AtomicU64) -> tauri::Result<u64> {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| std::io::Error::other("fence generation exhausted").into())
}

fn generation_mapping(generation: u64, monitors: Vec<MonitorInfo>) -> Vec<(String, MonitorInfo)> {
    monitors
        .into_iter()
        .enumerate()
        // 不依赖显示器名称清洗：同名/清洗碰撞、旧代尚未 Destroyed 都不会重用 label。
        .map(|(i, info)| (format!("fence-g{generation}-{i}"), info))
        .collect()
}

/// 初始导航被拦住，待映射完整发布后才导航到应用页。
/// 与当前 Windows Tauri WebviewUrl::App 的 URL 选择保持一致（默认 HTTP scheme）。
fn fence_url(app: &AppHandle) -> tauri::Result<Url> {
    let configured = if tauri::is_dev() {
        app.config().build.dev_url.as_ref()
    } else {
        match app.config().build.frontend_dist.as_ref() {
            Some(tauri::utils::config::FrontendDist::Url(url)) => Some(url),
            _ => None,
        }
    };
    let base = match configured {
        Some(url) => url.clone(),
        None => Url::parse("http://tauri.localhost").map_err(tauri::Error::InvalidUrl)?,
    };
    base.join("fence.html").map_err(tauri::Error::InvalidUrl)
}

/// 必须在 Tauri 主线程调用（setup 或 run_on_main_thread）。
/// close/destroy 在当前 runtime 都是异步：新代先就绪，再清理旧代，永不等待 label 复用。
pub fn create_all(app: &AppHandle) -> tauri::Result<()> {
    if !app.state::<crate::config::ConfigState>().settings.lock().desktop_enabled { return Ok(()); }
    // WebView2 构造可能泵送消息而重入主线程；不能让两个准备事务交错发布映射。
    let Some(_preparing) = PREPARING.try_lock() else {
        click_through::schedule_fence_recreate();
        return Ok(());
    };
    // 枚举失败不应先清退正在运行/准备的窗口。显式调用仍强制重建有效拓扑。
    let monitors = collect_monitors(app)?;
    // 连续拓扑变化取消尚未切换的一代；已排队的旧就绪/超时回调由 generation 拒绝。
    let pending = PENDING.lock().take();
    if let Some(pending) = pending {
        discard(app, pending);
    }
    let result = prepare_generation(app, monitors);
    if result.is_err() {
        cleanup_unused(app);
        recover_desktop();
    }
    result
}

/// WM_DISPLAYCHANGE 也可能在显示器未变化时广播；这时保持窗口和布局写权限。
pub(super) fn refresh_if_changed(app: &AppHandle) -> tauri::Result<bool> {
    let monitors = collect_monitors(app)?;
    // 准备中的目标代才是本次比较对象，FenceWindows 此时包含新旧两代。
    let pending_monitors = PENDING.lock().as_ref().map(|pending| {
        pending.windows.iter().map(|window| window.info.clone()).collect::<Vec<_>>()
    });
    let mapping = app.state::<FenceWindows>().0.lock().clone();
    let active_monitors: Vec<_> = mapping.iter().map(|(_, info)| info.clone()).collect();
    let active_windows_exist = pending_monitors.is_some()
        || mapping.iter().all(|(label, _)| app.get_webview_window(label).is_some());
    if !needs_monitor_refresh(
        &active_monitors,
        pending_monitors.as_deref(),
        &monitors,
        active_windows_exist,
    ) {
        tracing::debug!("display notification ignored: fence monitor layout unchanged");
        return Ok(false);
    }
    create_all(app)?;
    Ok(true)
}

fn needs_monitor_refresh(
    active: &[MonitorInfo],
    pending: Option<&[MonitorInfo]>,
    next: &[MonitorInfo],
    active_windows_exist: bool,
) -> bool {
    if pending.is_none() && !active_windows_exist {
        return true;
    }
    !super::same_monitor_layout(pending.unwrap_or(active), next)
}

fn collect_monitors(app: &AppHandle) -> tauri::Result<Vec<MonitorInfo>> {
    let primary_name = app.primary_monitor()?.and_then(|m| m.name().cloned());
    let monitors: Vec<MonitorInfo> = app
        .available_monitors()?
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let name = m.name().cloned().unwrap_or_else(|| format!("monitor-{i}"));
            let pos = m.position();
            let size = m.size();
            MonitorInfo {
                id: name.clone(),
                fingerprint: format!("{name}|{}x{}", size.width, size.height),
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                scale_factor: m.scale_factor(),
                is_primary: Some(&name) == primary_name.as_ref(),
            }
        })
        .collect();
    validate_monitors(&monitors)?;
    Ok(monitors)
}

fn validate_monitors(monitors: &[MonitorInfo]) -> tauri::Result<()> {
    if monitors.is_empty()
        || monitors.iter().any(|m| {
            m.width == 0
                || m.height == 0
                || m.width > i32::MAX as u32
                || m.height > i32::MAX as u32
                || !m.scale_factor.is_finite()
                || m.scale_factor <= 0.0
        })
    {
        return Err(std::io::Error::other("no usable monitors for fence rebuild").into());
    }
    Ok(())
}

fn prepare_generation(app: &AppHandle, monitors: Vec<MonitorInfo>) -> tauri::Result<()> {
    let generation = reserve_generation(&NEXT_GENERATION)?;
    let mapping = generation_mapping(generation, monitors);
    let destination = fence_url(app)?;
    let old_mapping = app.state::<FenceWindows>().0.lock().clone();
    let mut windows = Vec::new();
    for (label, info) in &mapping {
        let window = WebviewWindowBuilder::new(
            app,
            label,
            WebviewUrl::App(format!("fence.html#{STAGING_FRAGMENT}").into()),
        )
        // 初始 URL 仍属于应用 origin，保留 Tauri 的协议/IPC 初始化配置；
        // 不让前端在 get_window_monitor 映射就绪前启动和持久化错误分区。
        .on_navigation(|url| url.fragment() != Some(STAGING_FRAGMENT))
        .title("s-Aura")
        .decorations(false)
        .transparent(true)
        .skip_taskbar(true)
        .shadow(false)
        .focused(false)
        .visible(false)
        .build()?;
        // 托盘按 fence- 前缀批量显隐；准备期间即使被显示也不能接收输入。
        window.set_enabled(false)?;
        window.set_position(PhysicalPosition::new(info.x, info.y))?;
        window.set_size(PhysicalSize::new(info.width, info.height))?;
        let hwnd = window.hwnd()?.0 as isize;
        if hwnd == 0 {
            return Err(std::io::Error::other("fence window has no HWND").into());
        }
        window_layer::init_fence_window(hwnd);
        windows.push(PreparedWindow {
            window,
            hwnd,
            info: info.clone(),
            rects: Vec::new(),
        });
    }

    // 新代初始化可能清退/收养旧 fingerprint：停止旧窗输入，并在任何新页导航前
    // 一次撤销旧代写权限。已排队的旧 IPC/保存定时器即使在 COM 重入中执行也会被拒绝。
    suspend_input(app, &old_mapping)?;
    layout_writers()
        .lock()
        .replace(mapping.iter().map(|(label, _)| label.clone()).collect());

    // 一次发布完整的新旧映射；旧窗仅保留显示和回滚用途，不再拥有布局写权限。
    let mut combined = old_mapping.clone();
    combined.extend(mapping.iter().cloned());
    *app.state::<FenceWindows>().0.lock() = combined;
    let navigate: Vec<_> = windows.iter().map(|w| w.window.clone()).collect();
    *PENDING.lock() = Some(PendingRebuild {
        app: app.clone(),
        readiness: Readiness::new(generation, mapping.into_iter().map(|(label, _)| label)),
        old_mapping,
        windows,
    });
    for window in navigate {
        if let Err(e) = window.navigate(destination.clone()) {
            abort_generation(app, generation);
            return Err(e);
        }
    }
    // PageLoad Finished 不代表 React/布局加载完成，以首次交互区上报为就绪信号。
    let timeout_app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(READY_TIMEOUT_SECS));
        let app = timeout_app.clone();
        let _ = timeout_app.run_on_main_thread(move || {
            if abort_generation(&app, generation) {
                tracing::error!(
                    generation,
                    "fence rebuild timed out waiting for frontend readiness"
                );
                recover_desktop();
            }
        });
    });
    Ok(())
}

/// 仅接收尚未加入 click_through 的新代页面；所有屏就绪才派发主线程切换。
pub(super) fn regions_ready(label: &str, rects: Vec<click_through::Rect>) {
    let activate = {
        let mut guard = PENDING.lock();
        let Some(pending) = guard.as_mut() else {
            return;
        };
        let Some(window) = pending
            .windows
            .iter_mut()
            .find(|w| w.window.label() == label)
        else {
            return;
        };
        window.rects = rects;
        pending
            .readiness
            .report(label)
            .then(|| (pending.app.clone(), pending.readiness.generation))
    };
    if let Some((app, generation)) = activate {
        let app2 = app.clone();
        if let Err(e) = app.run_on_main_thread(move || activate_generation(&app2, generation)) {
            tracing::error!(generation, error = %e, "dispatch fence activation failed");
            // 保留待切换代及旧窗口，超时路径负责回滚，禁止在 IPC 线程操作 HWND。
        }
    }
}

fn activate_generation(app: &AppHandle, generation: u64) {
    // 即使下面 take 后 PENDING 暂时为空，LAYOUT_WRITERS 也持续只接受新代。
    // show/enable/cleanup 可能调用窗口过程，不能在这段时间重新开放旧页面写入。
    let pending = {
        let mut guard = PENDING.lock();
        if !guard
            .as_ref()
            .is_some_and(|p| p.readiness.complete(generation))
        {
            return;
        }
        guard.take().unwrap()
    };
    // 在真正切换时读取旧代可见性，保留准备期间用户通过托盘/双击改变的状态。
    let visible = pending
        .old_mapping
        .iter()
        .filter_map(|(label, _)| app.get_webview_window(label))
        .map(|w| w.is_visible())
        .collect::<tauri::Result<Vec<_>>>();
    let enabled = app.state::<crate::config::ConfigState>().settings.lock().desktop_enabled;
    let shown = enabled && match visible {
        Ok(states) => states.is_empty() || states.into_iter().any(|v| v),
        Err(e) => {
            tracing::error!(generation, error = %e, "read fence visibility failed");
            discard(app, pending);
            recover_desktop();
            return;
        }
    };
    let activation = pending.windows.iter().try_for_each(|window| {
        if shown {
            window.window.show()?;
        } else {
            window.window.hide()?;
        }
        // show() 会重写 tao 缓存中的扩展样式。新代此时尚未登记，
        // 必须在 show 后补回穿透位，再启用窗口，避免初始状态与 hook 不一致。
        window_layer::set_pass_through(window.hwnd, true);
        window.window.set_enabled(enabled)
    });
    if let Err(e) = activation {
        tracing::error!(generation, error = %e, "activate fence window failed");
        discard(app, pending);
        recover_desktop();
        return;
    }
    let retired: Vec<_> = pending
        .old_mapping
        .iter()
        .map(|(label, _)| label.clone())
        .collect();
    let mapping = pending
        .windows
        .iter()
        .map(|w| (w.window.label().to_string(), w.info.clone()))
        .collect();
    let registrations = pending
        .windows
        .into_iter()
        .map(|w| click_through::WindowRegistration {
            label: w.window.label().to_string(),
            hwnd: w.hwnd,
            origin: (w.info.x, w.info.y),
            size: (w.info.width as i32, w.info.height as i32),
            scale: w.info.scale_factor,
            rects: w.rects,
        })
        .collect();
    *app.state::<FenceWindows>().0.lock() = mapping;
    click_through::replace_windows(&retired, registrations);
    cleanup_unused(app);
    let auto_arrange = app.state::<crate::config::ConfigState>().settings.lock().auto_arrange;
    if RESTORE_TAKEOVER.swap(false, Ordering::SeqCst) && shown && auto_arrange {
        if let Err(e) = icons_layer::hide() {
            RESTORE_TAKEOVER.store(true, Ordering::SeqCst);
            tracing::warn!(error = %e, "restore takeover after fence recovery failed");
        }
    }
    tracing::info!(generation, "fence generation activated");
}

fn abort_generation(app: &AppHandle, generation: u64) -> bool {
    let pending = {
        let mut guard = PENDING.lock();
        match guard.as_ref() {
            Some(pending) if pending.readiness.generation == generation => {}
            _ => return false,
        }
        guard.take().unwrap()
    };
    discard(app, pending);
    true
}

fn discard(app: &AppHandle, _pending: PendingRebuild) {
    // 新代首次 ready 之前已经可能提交收养/清退。旧页面缓存不再是当前权威配置，
    // 绝不能恢复其写权限或编辑输入，否则会覆盖已迁移的栏。保留已落盘配置，
    // 两代都退役并恢复系统桌面；下一次重建/重启使用全新页面重新读取配置。
    layout_writers().lock().abandon();
    app.state::<FenceWindows>().0.lock().clear();
    cleanup_unused(app);
    recover_desktop();
}

fn suspend_input(app: &AppHandle, mapping: &[(String, MonitorInfo)]) -> tauri::Result<()> {
    // 先读完全部状态，读取失败不改任何窗口；禁用中途失败则恢复所有原状态。
    let input = mapping
        .iter()
        .filter_map(|(label, _)| app.get_webview_window(label))
        .map(|window| window.is_enabled().map(|enabled| (window, enabled)))
        .collect::<tauri::Result<Vec<_>>>()?;
    if let Err(e) = input
        .iter()
        .try_for_each(|(window, _)| window.set_enabled(false))
    {
        restore_input(&input);
        return Err(e);
    }
    Ok(())
}

fn restore_input(input: &[(WebviewWindow, bool)]) -> bool {
    let mut restored = true;
    for (window, enabled) in input {
        if let Err(e) = window.set_enabled(*enabled) {
            tracing::warn!(label = window.label(), error = %e, "restore fence input after rollback failed");
            restored = false;
        }
    }
    restored
}

/// 销毁只是排队；先使退役窗口隐藏、穿透并移除登记。
/// 清理失败的窗口仍由 Tauri 管理，下次重建再次清理，且绝不重用其 label。
fn cleanup_unused(app: &AppHandle) {
    let keep: HashSet<String> = app
        .state::<FenceWindows>()
        .0
        .lock()
        .iter()
        .map(|(l, _)| l.clone())
        .collect();
    let unused: Vec<_> = app
        .webview_windows()
        .into_iter()
        .filter(|(label, _)| label.starts_with("fence-") && !keep.contains(label))
        .collect();
    let labels: Vec<_> = unused.iter().map(|(label, _)| label.clone()).collect();
    click_through::replace_windows(&labels, Vec::new());
    for (label, window) in unused {
        if let Err(e) = window.set_enabled(false) {
            tracing::warn!(label, error = %e, "disable retired fence failed");
        }
        if let Ok(hwnd) = window.hwnd() {
            window_layer::set_pass_through(hwnd.0 as isize, true);
        }
        if let Err(e) = window.hide() {
            tracing::warn!(label, error = %e, "hide retired fence failed");
        }
        if let Err(e) = window.destroy() {
            tracing::warn!(label, error = %e, "destroy retired fence failed; will retry on rebuild");
        }
    }
}

fn recover_desktop() {
    if icons_layer::is_active() {
        RESTORE_TAKEOVER.store(true, Ordering::SeqCst);
    }
    icons_layer::show();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str) -> MonitorInfo {
        MonitorInfo {
            id: name.into(),
            fingerprint: format!("{name}|1920x1080"),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: true,
        }
    }

    fn writer_labels(labels: &[&str]) -> HashSet<String> {
        labels.iter().map(|label| (*label).to_string()).collect()
    }

    #[test]
    fn display_notification_keeps_matching_pending_target() {
        let active = vec![monitor("P")];
        let pending = vec![monitor("P"), monitor("S")];
        let next = vec![monitor("S"), monitor("P")];
        assert!(!needs_monitor_refresh(&active, Some(&pending), &next, false));
    }

    #[test]
    fn return_to_old_topology_does_not_keep_different_pending_target() {
        let active = vec![monitor("P")];
        let pending = vec![monitor("P"), monitor("S")];
        assert!(needs_monitor_refresh(&active, Some(&pending), &active, true));
    }

    #[test]
    fn unchanged_active_topology_requires_live_windows() {
        let active = vec![monitor("P")];
        assert!(!needs_monitor_refresh(&active, None, &active, true));
        assert!(needs_monitor_refresh(&active, None, &active, false));
    }

    #[test]
    fn active_topology_reordering_does_not_rebuild() {
        let active = vec![monitor("P"), monitor("S")];
        let next = vec![monitor("S"), monitor("P")];
        assert!(!needs_monitor_refresh(&active, None, &next, true));
    }

    #[test]
    fn real_monitor_changes_still_request_refresh() {
        let active = vec![monitor("P")];
        let mut moved = active.clone();
        moved[0].x = -1920;
        let mut scaled = active.clone();
        scaled[0].scale_factor = 1.25;
        let mut primary = active.clone();
        primary[0].is_primary = false;
        for next in [moved, scaled, primary, vec![monitor("P"), monitor("S")]] {
            assert!(needs_monitor_refresh(&active, None, &next, true));
        }
    }

    #[test]
    fn unusable_monitor_snapshot_is_rejected_before_rebuild() {
        assert!(validate_monitors(&[]).is_err());
        assert!(validate_monitors(&[monitor("P")]).is_ok());
        for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let mut invalid = monitor("P");
            invalid.scale_factor = scale;
            assert!(validate_monitors(&[invalid]).is_err());
        }
        for dimension in [0, i32::MAX as u32 + 1] {
            let mut invalid = monitor("P");
            invalid.width = dimension;
            assert!(validate_monitors(&[invalid]).is_err());
            let mut invalid = monitor("P");
            invalid.height = dimension;
            assert!(validate_monitors(&[invalid]).is_err());
        }
    }

    #[test]
    fn layout_writers_default_deny_unknown_and_fence_like_labels() {
        let writers = LayoutWriters::default();
        for label in [
            "fence-g1-0",
            "fence-anything",
            "native-fence-0",
            "settings",
            "",
        ] {
            assert!(!writers.accepts(label));
        }
    }

    #[test]
    fn layout_writer_cutover_revokes_old_before_accepting_new_initialization() {
        let mut writers = LayoutWriters::default();
        writers.replace(writer_labels(&["fence-g1-0", "fence-g1-1"]));
        let old = writers.replace(writer_labels(&["fence-g2-0", "fence-g2-1"]));
        assert_eq!(old, writer_labels(&["fence-g1-0", "fence-g1-1"]));
        assert!(!writers.accepts("fence-g1-0"));
        assert!(!writers.accepts("fence-g1-1"));
        assert!(writers.accepts("fence-g2-0"));
        assert!(writers.accepts("fence-g2-1"));
        assert!(!writers.accepts("fence-g3-0"));
    }

    #[test]
    fn taking_or_dropping_pending_snapshot_does_not_reopen_old_writers() {
        let mut writers = LayoutWriters::default();
        writers.replace(writer_labels(&["fence-g1-0"]));
        let mut pending_snapshot = Some(writers.replace(writer_labels(&["fence-g2-0"])));
        let activation_snapshot = pending_snapshot.take();
        assert!(pending_snapshot.is_none());
        assert!(!writers.accepts("fence-g1-0"));
        assert!(writers.accepts("fence-g2-0"));
        // 成功激活只丢弃旧快照，不能因 PENDING 为空而接受仍未 Destroyed 的旧窗。
        drop(activation_snapshot);
        assert!(!writers.accepts("fence-g1-0"));
        assert!(writers.accepts("fence-g2-0"));
    }

    #[test]
    fn layout_writer_rollback_never_reauthorizes_stale_pages() {
        let mut writers = LayoutWriters::default();
        writers.replace(writer_labels(&["fence-g1-0"]));
        writers.replace(writer_labels(&["fence-g2-0"]));
        writers.abandon();
        assert!(!writers.accepts("fence-g1-0"));
        assert!(!writers.accepts("fence-g2-0"));
        // 只有新建页面重新读权威配置，才能获得下一代权限。
        writers.replace(writer_labels(&["fence-g3-0"]));
        assert!(!writers.accepts("fence-g1-0"));
        assert!(!writers.accepts("fence-g2-0"));
        assert!(writers.accepts("fence-g3-0"));
    }

    #[test]
    fn failed_initial_generation_restores_deny_all() {
        let mut writers = LayoutWriters::default();
        let old = writers.replace(writer_labels(&["fence-g1-0"]));
        assert!(old.is_empty());
        writers.abandon();
        assert!(!writers.accepts("fence-g1-0"));
    }

    #[test]
    fn cancelled_generation_cannot_write_during_retry_or_after_retry_commit() {
        let mut writers = LayoutWriters::default();
        writers.replace(writer_labels(&["fence-g1-0"]));
        writers.replace(writer_labels(&["fence-g2-0"]));
        writers.abandon();
        let retry_snapshot = writers.replace(writer_labels(&["fence-g3-0"]));
        assert!(!writers.accepts("fence-g1-0"));
        assert!(!writers.accepts("fence-g2-0"));
        assert!(writers.accepts("fence-g3-0"));
        drop(retry_snapshot);
        assert!(!writers.accepts("fence-g2-0"));
        assert!(writers.accepts("fence-g3-0"));
    }

    #[test]
    fn cancelled_migration_cannot_lose_adopted_fences_to_old_page_cache() {
        let writers = Mutex::new(LayoutWriters::default());
        writers.lock().replace(writer_labels(&["fence-g1-0"]));
        let mut authority = std::collections::HashMap::from([("P", vec!["A"]), ("S", vec!["B"])]);
        writers.lock().replace(writer_labels(&["fence-g2-0"]));
        authorized_write(&writers, "fence-g2-0", || {
            authority.insert("P", vec!["A", "B"]);
            authority.remove("S");
            Ok(())
        })
        .unwrap();
        // 超时/连续拓扑变化发生于新代保存之后、全屏 ready 之前。
        writers.lock().abandon();
        assert!(authorized_write(&writers, "fence-g1-0", || {
            authority.insert("P", vec!["A"]);
            Ok(())
        })
        .is_err());
        assert!(authorized_write(&writers, "fence-g2-0", || Ok(())).is_err());
        assert_eq!(authority["P"], ["A", "B"]);
        assert!(!authority.contains_key("S"));
    }

    #[test]
    fn writer_lease_covers_the_whole_commit_before_cutover() {
        use std::sync::{mpsc::channel, Arc};
        let writers = Arc::new(Mutex::new(LayoutWriters::default()));
        writers.lock().replace(writer_labels(&["old"]));
        let (started, start) = channel();
        let (release, released) = channel();
        let old_writers = writers.clone();
        let save = std::thread::spawn(move || {
            authorized_write(&old_writers, "old", || {
                started.send(()).unwrap();
                released.recv().unwrap();
                Ok("committed")
            })
        });
        start.recv().unwrap();
        assert!(
            writers.try_lock().is_none(),
            "authorization must retain the barrier through commit"
        );
        let next_writers = writers.clone();
        let cutover = std::thread::spawn(move || {
            next_writers.lock().replace(writer_labels(&["new"]));
        });
        release.send(()).unwrap();
        assert_eq!(save.join().unwrap().unwrap(), "committed");
        cutover.join().unwrap();
        assert!(authorized_write(&writers, "old", || Ok(())).is_err());
        assert!(authorized_write(&writers, "new", || Ok(())).is_ok());
    }

    #[test]
    fn generation_labels_are_unique_even_for_duplicate_or_unsanitized_names() {
        let mapping = generation_mapping(
            1,
            vec![
                monitor("\\\\.\\DISPLAY1"),
                monitor("x?"),
                monitor("x*"),
                monitor("x?"),
            ],
        );
        let labels: HashSet<_> = mapping.iter().map(|(label, _)| label).collect();
        assert_eq!(labels.len(), mapping.len());
        assert!(labels
            .iter()
            .all(|l| l.starts_with("fence-")
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')));
        assert_eq!(mapping[1].1.id, "x?");
    }

    #[test]
    fn pending_destruction_or_failed_attempt_never_reuses_labels() {
        let counter = AtomicU64::new(1);
        let old = generation_mapping(reserve_generation(&counter).unwrap(), vec![monitor("same")]);
        let failed =
            generation_mapping(reserve_generation(&counter).unwrap(), vec![monitor("same")]);
        let retry =
            generation_mapping(reserve_generation(&counter).unwrap(), vec![monitor("same")]);
        assert_ne!(old[0].0, failed[0].0);
        assert_ne!(failed[0].0, retry[0].0);
        assert_ne!(old[0].0, retry[0].0);
    }

    #[test]
    fn generation_exhaustion_does_not_wrap() {
        let counter = AtomicU64::new(u64::MAX);
        assert!(reserve_generation(&counter).is_err());
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }

    #[test]
    fn readiness_requires_every_monitor_and_queues_only_once() {
        let mut state = Readiness::new(2, ["fence-g2-0".into(), "fence-g2-1".into()]);
        assert!(!state.report("fence-g1-0"));
        assert!(!state.report("fence-g2-1"));
        assert!(!state.report("fence-g2-1"));
        assert!(!state.complete(2));
        assert!(state.report("fence-g2-0"));
        assert!(state.complete(2));
        assert!(!state.complete(1));
        assert!(!state.report("fence-g2-0"));
    }

    #[test]
    fn empty_generation_never_activates() {
        assert!(!Readiness::new(1, Vec::new()).complete(1));
    }
}
