//! 桌面目录监听（架构 §3.4 / T2-3）：notify + 500ms 防抖 + 增量 diff 事件。
//! v1.2（架构 §13.3）：升级为动态注册表——桌面 2 目录常驻 + 传送门目录运行期增删，
//! 事件按根目录路由（桌面 → 快照 diff；传送门 → NativeEvent::PortalChanged）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::config::{ConfigState, DesktopItem};
use crate::shell::ShellHandle;

/// 当前桌面项快照（id → item），list_desktop_items 与 watcher 共用。
#[derive(Default)]
pub struct DesktopModel {
    pub items: Mutex<HashMap<String, DesktopItem>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemsChanged {
    added: Vec<DesktopItem>,
    removed: Vec<String>,
    renamed: Vec<RenamedItem>,
}

const DEBOUNCE_DELAY: Duration = Duration::from_millis(500);
const MAX_DEBOUNCE_WAIT: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RenamedItem {
    id: String,
    item: DesktopItem,
}

/// 监听线程消息：fs 事件 + 传送门注册控制（v1.2）。
enum WatchMsg {
    Fs(Vec<PathBuf>, Option<(String, String)>),
    /// notify 错误通道（盘符拔出等 ReadDirectoryChangesW 失败，审计 v1.2 P1-1）：
    /// 携带可定位路径则精确路由，否则全量标脏，由重枚举落入 Unavailable 链路
    FsError(Vec<PathBuf>),
    PortalWatch { fence_id: String, dir: PathBuf },
    PortalUnwatch { fence_id: String },
}

static CMD_TX: OnceLock<std::sync::mpsc::Sender<WatchMsg>> = OnceLock::new();

/// v1.2 注册/更新传送门目录监听（创建/更换文件夹/启动加载/失效恢复时调用，任意线程）。
pub fn portal_watch(fence_id: &str, dir: &str) {
    if let Some(tx) = CMD_TX.get() {
        let _ = tx.send(WatchMsg::PortalWatch {
            fence_id: fence_id.to_string(),
            dir: PathBuf::from(dir),
        });
    }
}

/// v1.2 注销传送门目录监听（删除栏/转回普通栏/目标失效时调用）。
pub fn portal_unwatch(fence_id: &str) {
    if let Some(tx) = CMD_TX.get() {
        let _ = tx.send(WatchMsg::PortalUnwatch {
            fence_id: fence_id.to_string(),
        });
    }
}

/// 以最新枚举结果刷新快照，返回 (added, removed)。
pub fn refresh_snapshot(
    model: &DesktopModel,
    latest: Vec<DesktopItem>,
) -> (Vec<DesktopItem>, Vec<String>) {
    let change = reconcile_snapshot(model, latest, &[]);
    (change.added, change.removed)
}

fn reconcile_snapshot(model: &DesktopModel, latest: Vec<DesktopItem>, rename_hints: &[(String, String)]) -> ItemsChanged {
    let mut map = model.items.lock();
    let new_map: HashMap<String, DesktopItem> =
        latest.into_iter().map(|i| (i.id.clone(), i)).collect();
    let mut renamed = Vec::new();
    let mut renamed_from = HashSet::new();
    let mut renamed_to = HashSet::new();
    // 仅系统明确报告的重命名且两端快照相符时保留归属，不凭大小/时间猜身份。
    for (old, new) in rename_hints {
        let mut target = new;
        let mut visited = HashSet::from([old.as_str()]);
        for (from, to) in rename_hints {
            if from == target && visited.insert(target.as_str()) { target = to; }
        }
        if old != target && !renamed_from.contains(old.as_str()) && map.contains_key(old) && !new_map.contains_key(old) && !map.contains_key(target) {
            if let Some(item) = new_map.get(target) {
                renamed.push(RenamedItem { id: old.clone(), item: item.clone() });
                renamed_from.insert(old.as_str()); renamed_to.insert(target.as_str());
            }
        }
    }
    let added = new_map
        .values()
        .filter(|i| !renamed_to.contains(i.id.as_str()) && map.get(&i.id) != Some(*i))
        .cloned()
        .collect();
    let removed = map
        .keys()
        .filter(|id| !new_map.contains_key(*id) && !renamed_from.contains(id.as_str()))
        .cloned()
        .collect();
    *map = new_map;
    ItemsChanged { added, removed, renamed }
}

/// 启动桌面目录监听线程（事件驱动，零轮询）。
pub fn start(app: AppHandle, shell: ShellHandle, model: Arc<DesktopModel>) {
    std::thread::Builder::new()
        .name("saura-watcher".into())
        .spawn(move || run(app, shell, model))
        .expect("spawn watcher thread");
}

fn run(app: AppHandle, shell: ShellHandle, model: Arc<DesktopModel>) {
    let (tx, rx) = std::sync::mpsc::channel::<WatchMsg>();
    let fs_tx = tx.clone();
    let mut watcher = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        match res {
            Ok(ev) => {
                let rename = if matches!(ev.kind, notify::EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::Both))) && ev.paths.len() == 2 {
                    Some((ev.paths[0].to_string_lossy().to_string(), ev.paths[1].to_string_lossy().to_string()))
                } else { None };
                let _ = fs_tx.send(WatchMsg::Fs(ev.paths, rename));
            }
            Err(e) => {
                tracing::warn!(error = %e, "fs watch error");
                let _ = fs_tx.send(WatchMsg::FsError(e.paths));
            }
        }
    }) {
        Ok(w) => w,
        Err(e) => {
            tracing::error!(error = %e, "create fs watcher failed");
            return;
        }
    };
    let desktop_dirs = crate::shell::desktop_dirs();
    for dir in &desktop_dirs {
        if let Err(e) = watcher.watch(dir, RecursiveMode::NonRecursive) {
            tracing::warn!(dir = %dir.display(), error = %e, "watch desktop dir failed");
        }
    }
    let _ = CMD_TX.set(tx);
    tracing::info!("desktop watcher started");

    // v1.2 传送门注册表：fence_id → 目录；目录 → (引用计数, watch 已挂载)
    // 同目录多栏共享一份 watch；挂载失败（目录暂不可用）时 active=false，
    // 恢复探活重新 Add 时重试挂载
    let mut portals: HashMap<String, PathBuf> = HashMap::new();
    let mut watch_refs: HashMap<PathBuf, (usize, bool)> = HashMap::new();

    loop {
        let Ok(first) = rx.recv() else { break };
        let mut desktop_dirty = false;
        let mut portal_dirty: HashSet<String> = HashSet::new();
        let mut rename_hints = Vec::new();

        let handle = |msg: WatchMsg,
                          watcher: &mut notify::RecommendedWatcher,
                          portals: &mut HashMap<String, PathBuf>,
                          watch_refs: &mut HashMap<PathBuf, (usize, bool)>,
                          desktop_dirty: &mut bool,
                          portal_dirty: &mut HashSet<String>,
                          rename_hints: &mut Vec<(String, String)>| {
            match msg {
                WatchMsg::Fs(paths, rename) => {
                    if let Some(rename) = rename { rename_hints.push(rename); }
                    for p in paths {
                        // NonRecursive：事件路径为根目录本身或其直接子项
                        let roots = [Some(p.as_path()), p.parent()];
                        for root in roots.into_iter().flatten() {
                            if desktop_dirs.iter().any(|d| d == root) {
                                *desktop_dirty = true;
                            }
                            for (fid, dir) in portals.iter() {
                                if dir == root {
                                    portal_dirty.insert(fid.clone());
                                }
                            }
                        }
                    }
                }
                WatchMsg::FsError(paths) => {
                    // 错误可定位则精确路由；否则全量标脏（重枚举失败自然进入
                    // Unavailable → unwatch → 探活恢复链路，active 标志随 entry 移除复位）
                    let mut matched = false;
                    for p in &paths {
                        let roots = [Some(p.as_path()), p.parent()];
                        for root in roots.into_iter().flatten() {
                            if desktop_dirs.iter().any(|d| d == root) {
                                *desktop_dirty = true;
                                matched = true;
                            }
                            for (fid, dir) in portals.iter() {
                                if dir == root {
                                    portal_dirty.insert(fid.clone());
                                    matched = true;
                                }
                            }
                        }
                    }
                    if !matched {
                        *desktop_dirty = true;
                        portal_dirty.extend(portals.keys().cloned());
                    }
                }
                WatchMsg::PortalWatch { fence_id, dir } => {
                    let is_desktop = desktop_dirs.iter().any(|d| d == &dir);
                    if portals.get(&fence_id) != Some(&dir) {
                        if let Some(old) = portals.remove(&fence_id) {
                            release_watch(watcher, watch_refs, &old, &desktop_dirs);
                        }
                        let entry = watch_refs.entry(dir.clone()).or_insert((0, is_desktop));
                        entry.0 += 1;
                        portals.insert(fence_id, dir.clone());
                    }
                    // 未挂载（新增或此前失败）则（重）试挂载；恢复探活复用此路径
                    if let Some(entry) = watch_refs.get_mut(&dir) {
                        if !entry.1 && !is_desktop {
                            match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                                Ok(()) => entry.1 = true,
                                Err(e) => tracing::warn!(
                                    dir = %dir.display(), error = %e, "watch portal dir failed"
                                ),
                            }
                        }
                    }
                }
                WatchMsg::PortalUnwatch { fence_id } => {
                    if let Some(old) = portals.remove(&fence_id) {
                        release_watch(watcher, watch_refs, &old, &desktop_dirs);
                    }
                }
            }
        };

        handle(
            first,
            &mut watcher,
            &mut portals,
            &mut watch_refs,
            &mut desktop_dirty,
            &mut portal_dirty,
            &mut rename_hints,
        );
        // 500ms 静默合并，连续事件最多等待 1500ms，避免长时间饥饿；
        // 期间到达的注册命令同样即时生效
        if desktop_dirty || !portal_dirty.is_empty() {
            let started = Instant::now();
            while let Some(wait) = debounce_wait(started.elapsed()) {
                let Ok(msg) = rx.recv_timeout(wait) else { break };
                handle(
                    msg,
                    &mut watcher,
                    &mut portals,
                    &mut watch_refs,
                    &mut desktop_dirty,
                    &mut portal_dirty,
                    &mut rename_hints,
                );
            }
        }

        for fence_id in portal_dirty.drain() {
            tracing::debug!(fence = %fence_id, "portal dir changed");
            crate::native::notify(crate::native::NativeEvent::PortalChanged { fence_id });
        }

        if !desktop_dirty {
            continue;
        }
        let include_virtual = app
            .state::<ConfigState>()
            .settings
            .lock()
            .manage_system_icons;
        let latest = match shell.list_items_checked(include_virtual) {
            Ok(items) => items,
            Err(error) => {
                tracing::warn!(%error, "desktop refresh unavailable; retaining current snapshot");
                continue;
            }
        };
        let change = reconcile_snapshot(&model, latest, &rename_hints);
        if change.added.is_empty() && change.removed.is_empty() && change.renamed.is_empty() {
            continue;
        }
        tracing::debug!(added = change.added.len(), removed = change.removed.len(), renamed = change.renamed.len(), "desktop changed");
        crate::native::notify(crate::native::NativeEvent::Items {
            removed: change.removed.clone(),
            renamed: change.renamed.iter().map(|item| (item.id.clone(), item.item.id.clone())).collect(),
        });
        let _ = app.emit(
            "desktop-items-changed",
            change,
        );
    }
}

fn debounce_wait(elapsed: Duration) -> Option<Duration> {
    MAX_DEBOUNCE_WAIT.checked_sub(elapsed).filter(|remaining| !remaining.is_zero())
        .map(|remaining| remaining.min(DEBOUNCE_DELAY))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str, version: &str) -> DesktopItem { DesktopItem { id: id.into(), path: id.into(), version: version.into(), ..Default::default() } }
    #[test]
    fn same_path_content_change_is_an_upsert() {
        let model = DesktopModel::default(); refresh_snapshot(&model, vec![item("a", "old")]);
        let change = reconcile_snapshot(&model, vec![item("a", "new")], &[]);
        assert_eq!(change.added, vec![item("a", "new")]); assert!(change.removed.is_empty());
        assert_eq!(model.items.lock()["a"].version, "new");
    }
    #[test]
    fn explicit_rename_emits_identity_mapping_without_delete_add() {
        let model = DesktopModel::default(); refresh_snapshot(&model, vec![item("old", "1")]);
        let change = reconcile_snapshot(&model, vec![item("new", "1")], &[("old".into(), "new".into())]);
        assert!(change.added.is_empty()); assert!(change.removed.is_empty());
        assert_eq!(change.renamed.len(), 1); assert_eq!(change.renamed[0].id, "old");
        assert_eq!(change.renamed[0].item.id, "new");
    }
    #[test]
    fn similar_files_without_rename_signal_are_not_guessed_as_same_identity() {
        let model = DesktopModel::default(); refresh_snapshot(&model, vec![item("old", "1")]);
        let change = reconcile_snapshot(&model, vec![item("new", "1")], &[]);
        assert_eq!(change.added.len(), 1); assert_eq!(change.removed, vec!["old"]); assert!(change.renamed.is_empty());
    }
    #[test]
    fn successive_renames_in_one_batch_preserve_original_identity() {
        let model = DesktopModel::default(); refresh_snapshot(&model, vec![item("old", "1")]);
        let change = reconcile_snapshot(&model, vec![item("final", "2")],
            &[("old".into(), "middle".into()), ("middle".into(), "final".into())]);
        assert!(change.added.is_empty()); assert!(change.removed.is_empty());
        assert_eq!(change.renamed.len(), 1); assert_eq!(change.renamed[0].id, "old");
        assert_eq!(change.renamed[0].item.id, "final");
    }
    #[test]
    fn continuous_events_cannot_extend_maximum_debounce() {
        assert_eq!(debounce_wait(Duration::ZERO), Some(DEBOUNCE_DELAY));
        assert_eq!(debounce_wait(Duration::from_millis(1400)), Some(Duration::from_millis(100)));
        assert_eq!(debounce_wait(MAX_DEBOUNCE_WAIT), None);
    }
}

/// 引用计数减一，归零时解除 watch（桌面常驻目录永不解除）。
fn release_watch(
    watcher: &mut notify::RecommendedWatcher,
    watch_refs: &mut HashMap<PathBuf, (usize, bool)>,
    dir: &PathBuf,
    desktop_dirs: &[PathBuf],
) {
    if let Some((count, active)) = watch_refs.get_mut(dir) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            let was_active = *active;
            watch_refs.remove(dir);
            if was_active && !desktop_dirs.iter().any(|d| d == dir) {
                let _ = watcher.unwatch(dir);
            }
        }
    }
}
