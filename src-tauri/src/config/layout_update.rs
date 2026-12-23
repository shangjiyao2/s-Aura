//! FB-01/04、LAY-01：WebView 只提交自己的分区；在同一写锁内验证全局归属与清退。

use super::{Layout, MonitorLayout};
use parking_lot::Mutex;
use std::collections::HashSet;

pub(super) struct MonitorUpdate {
    pub fingerprint: String,
    pub monitor: MonitorLayout,
    pub unassigned_id: Option<String>,
    pub can_set_default: bool,
    pub retire: Vec<String>,
}

fn merged(
    layout: &Layout,
    update: MonitorUpdate,
    online: &HashSet<String>,
) -> Result<Layout, String> {
    if !online.contains(&update.fingerprint) {
        return Err("layout owner monitor is not online".into());
    }
    if update.retire.iter().any(|fp| online.contains(fp)) {
        return Err("cannot retire an online monitor layout".into());
    }
    let mut foreign_items = HashSet::new();
    let mut foreign_fences = HashSet::new();
    for (fingerprint, monitor) in &layout.monitors {
        if fingerprint != &update.fingerprint && online.contains(fingerprint) {
            for fence in &monitor.fences {
                foreign_fences.insert(fence.id.as_str());
                foreign_items.extend(fence.items.iter().map(String::as_str));
            }
        }
    }
    let mut local_items = HashSet::new();
    let mut local_fences = HashSet::new();
    for fence in &update.monitor.fences {
        if foreign_fences.contains(fence.id.as_str()) || !local_fences.insert(fence.id.as_str()) {
            return Err(format!("fence already belongs to a monitor: {}", fence.id));
        }
        for id in &fence.items {
            if foreign_items.contains(id.as_str()) || !local_items.insert(id.as_str()) {
                return Err(format!("desktop item already has another fence: {id}"));
            }
        }
    }
    let mut next = layout.clone();
    for fingerprint in update.retire {
        next.monitors.remove(&fingerprint);
    }
    next.monitors
        .insert(update.fingerprint.clone(), update.monitor);
    if update.can_set_default {
        if let Some(id) = update.unassigned_id {
            let primary = next.monitors.get(&update.fingerprint);
            if !primary
                .map(|m| {
                    m.fences
                        .iter()
                        .any(|f| f.id == id && f.portal_path.is_none())
                })
                .unwrap_or(false)
            {
                return Err("default fence must belong to the primary monitor".into());
            }
            next.unassigned_fence_id = Some(id);
        }
    }
    if let Some(id) = &next.unassigned_fence_id {
        let valid = next.monitors.values().any(|m| {
            m.fences
                .iter()
                .any(|f| &f.id == id && f.portal_path.is_none())
        });
        if !valid {
            return Err("default fence no longer exists; reload layout before saving".into());
        }
    }
    Ok(next)
}

/// 锁覆盖校验、落盘及内存提交；保存失败保留原内存，不让过期客户端覆盖其他窗口。
pub(super) fn save(
    state: &Mutex<Layout>,
    update: MonitorUpdate,
    online: &HashSet<String>,
    persist: impl FnOnce(&Layout) -> Result<(), String>,
) -> Result<(), String> {
    let mut layout = state.lock();
    let next = merged(&layout, update, online)?;
    persist(&next)?;
    *layout = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Anchor, FenceConfig, FenceSize};
    use std::sync::{Arc, Barrier};

    fn fence(id: &str, items: &[&str]) -> FenceConfig {
        FenceConfig {
            id: id.into(),
            title: id.into(),
            anchor: Anchor {
                x_pct: 0.0,
                y_pct: 0.0,
            },
            size: FenceSize { w: 320.0, h: 260.0 },
            collapsed: false,
            items: items.iter().map(|s| s.to_string()).collect(),
            view_mode: "icons".into(),
            dock: None,
            dock_style: None,
            portal_path: None,
            portal_sort: None,
        }
    }
    fn layout() -> Layout {
        let mut layout = Layout::default();
        layout.monitors.insert(
            "P".into(),
            MonitorLayout {
                fences: vec![fence("U", &["a"])],
            },
        );
        layout.monitors.insert(
            "S".into(),
            MonitorLayout {
                fences: vec![fence("F", &["b"])],
            },
        );
        layout.unassigned_fence_id = Some("U".into());
        layout
    }
    fn online() -> HashSet<String> {
        ["P".into(), "S".into()].into_iter().collect()
    }
    fn update(fp: &str, id: &str, items: &[&str]) -> MonitorUpdate {
        MonitorUpdate {
            fingerprint: fp.into(),
            monitor: MonitorLayout {
                fences: vec![fence(id, items)],
            },
            unassigned_id: Some("U".into()),
            can_set_default: fp == "P",
            retire: Vec::new(),
        }
    }

    #[test]
    fn primary_cannot_reclaim_secondary_items() {
        assert!(merged(&layout(), update("P", "U", &["a", "b"]), &online()).is_err());
    }
    #[test]
    fn released_foreign_items_can_be_assigned_after_reread() {
        let first = merged(&layout(), update("S", "F", &[]), &online()).unwrap();
        let next = merged(&first, update("P", "U", &["a", "b"]), &online()).unwrap();
        assert_eq!(next.monitors["P"].fences[0].items, ["a", "b"]);
    }
    #[test]
    fn reconnected_monitor_cannot_be_retired_by_stale_snapshot() {
        let mut request = update("P", "U", &["a"]);
        request.retire.push("S".into());
        assert!(merged(&layout(), request, &online()).is_err());
    }
    #[test]
    fn offline_partition_can_be_adopted_atomically() {
        let mut request = update("P", "U", &["a", "b"]);
        request.retire.push("S".into());
        let next = merged(&layout(), request, &["P".into()].into_iter().collect()).unwrap();
        assert!(!next.monitors.contains_key("S"));
        assert_eq!(next.monitors["P"].fences[0].items, ["a", "b"]);
    }
    #[test]
    fn stale_default_id_is_not_committed() {
        let mut request = update("P", "U", &["a"]);
        request.unassigned_id = Some("removed-default".into());
        assert!(merged(&layout(), request, &online()).is_err());
    }
    #[test]
    fn late_secondary_snapshot_cannot_restore_an_old_live_default() {
        let mut request = update("S", "F", &["b"]);
        request.unassigned_id = Some("F".into());
        let next = merged(&layout(), request, &online()).unwrap();
        assert_eq!(next.unassigned_fence_id.as_deref(), Some("U"));
        let mut deletion = update("S", "replacement", &["b"]);
        deletion.unassigned_id = Some("F".into());
        let next = merged(&next, deletion, &online()).unwrap();
        assert_eq!(next.unassigned_fence_id.as_deref(), Some("U"));
        assert_eq!(next.monitors["S"].fences[0].id, "replacement");
    }

    #[test]
    fn secondary_cannot_set_default_on_first_install() {
        let mut initial = layout();
        initial.unassigned_fence_id = None;
        let mut request = update("S", "F", &["b"]);
        request.unassigned_id = Some("F".into());
        assert!(merged(&initial, request, &online())
            .unwrap()
            .unassigned_fence_id
            .is_none());
    }

    #[test]
    fn primary_cannot_set_default_to_a_foreign_or_portal_fence() {
        let mut request = update("P", "U", &["a"]);
        request.unassigned_id = Some("F".into());
        assert!(merged(&layout(), request, &online()).is_err());
        let mut request = update("P", "U", &["a"]);
        request.monitor.fences[0].portal_path = Some("folder".into());
        assert!(merged(&layout(), request, &online()).is_err());
    }

    #[test]
    fn duplicate_local_assignment_is_rejected() {
        assert!(merged(&layout(), update("P", "U", &["a", "a"]), &online()).is_err());
    }
    #[test]
    fn failed_read_of_online_monitors_cannot_authorize_write() {
        assert!(merged(&layout(), update("P", "U", &["a"]), &HashSet::new()).is_err());
    }
    #[test]
    fn failed_persistence_keeps_authority_unchanged() {
        let state = Mutex::new(layout());
        assert!(
            save(&state, update("P", "U", &["a", "c"]), &online(), |_| Err(
                "disk error".into()
            ))
            .is_err()
        );
        assert_eq!(state.lock().monitors["P"].fences[0].items, ["a"]);
    }
    #[test]
    fn concurrent_claims_have_only_one_winner() {
        let state = Arc::new(Mutex::new(layout()));
        let barrier = Arc::new(Barrier::new(2));
        let jobs: Vec<_> = [("P", "U", vec!["a", "c"]), ("S", "F", vec!["b", "c"])]
            .into_iter()
            .map(|(fp, id, items)| {
                let state = state.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    save(&state, update(fp, id, &items), &online(), |_| Ok(())).is_ok()
                })
            })
            .collect();
        let wins = jobs
            .into_iter()
            .map(|job| usize::from(job.join().unwrap()))
            .sum::<usize>();
        assert_eq!(wins, 1);
        let layout = state.lock();
        assert_eq!(
            layout
                .monitors
                .values()
                .flat_map(|m| &m.fences)
                .flat_map(|f| &f.items)
                .filter(|id| id.as_str() == "c")
                .count(),
            1
        );
    }
}
