//! 按物理屏幕组合保存布局；临时迁移不覆盖原屏幕组合的档案。
use super::{Layout, MonitorLayout};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub id: String,
    pub legacy: String,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyProfile {
    pub screens: Vec<Screen>,
    pub monitors: HashMap<String, MonitorLayout>,
    #[serde(default)]
    pub reference: HashMap<String, MonitorLayout>,
    pub unassigned_fence_id: Option<String>,
    pub used: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TopologyState {
    pub active: String,
    pub profiles: HashMap<String, TopologyProfile>,
    pub legacy: HashMap<String, MonitorLayout>,
    pub homes: HashMap<String, String>,
    pub sequence: u64,
}

pub fn key(screens: &[Screen]) -> Result<String, String> {
    if screens.is_empty() || screens.len() > 32 || screens.iter().filter(|s| s.primary).count() != 1
    {
        return Err("Invalid display topology".into());
    }
    let mut ids = HashSet::new();
    for s in screens {
        if s.id.is_empty()
            || !ids.insert(&s.id)
            || !s.width.is_finite()
            || !s.height.is_finite()
            || s.width < 160.
            || s.height < 120.
            || !s.scale.is_finite()
            || s.scale <= 0.
        {
            return Err("Invalid or ambiguous display identity".into());
        }
    }
    let mut ids: Vec<_> = ids.into_iter().collect();
    ids.sort();
    serde_json::to_string(&ids).map_err(|e| e.to_string())
}

fn fit(layout: &mut Layout, screens: &[Screen]) {
    let primary = screens.iter().find(|s| s.primary).unwrap();
    let online: HashSet<_> = screens.iter().map(|s| s.id.as_str()).collect();
    let offline: Vec<_> = layout
        .monitors
        .keys()
        .filter(|id| !online.contains(id.as_str()))
        .cloned()
        .collect();
    for id in offline {
        if let Some(section) = layout.monitors.remove(&id) {
            layout
                .monitors
                .entry(primary.id.clone())
                .or_default()
                .fences
                .extend(section.fences);
        }
    }
    // 默认栏属于当前主屏；移屏不产生新默认 ID。
    if let Some(default) = layout.unassigned_fence_id.clone() {
        let owner = layout
            .monitors
            .iter()
            .find(|(_, m)| m.fences.iter().any(|f| f.id == default))
            .map(|(id, _)| id.clone());
        if let Some(owner) = owner.filter(|id| *id != primary.id) {
            let section = layout.monitors.get_mut(&owner).unwrap();
            if let Some(index) = section.fences.iter().position(|f| f.id == default) {
                let fence = section.fences.remove(index);
                layout
                    .monitors
                    .entry(primary.id.clone())
                    .or_default()
                    .fences
                    .push(fence);
            }
        }
    }
    let mut seen_fences = HashSet::new();
    let mut seen_items = HashSet::new();
    let mut ordered = screens.to_vec();
    ordered.sort_by_key(|s| (!s.primary, s.id.clone()));
    for screen in ordered {
        let section = layout.monitors.entry(screen.id).or_default();
        section.fences.retain(|f| seen_fences.insert(f.id.clone()));
        for f in &mut section.fences {
            f.size.w = f.size.w.max(160.).min(screen.width);
            f.size.h = f.size.h.max(120.).min(screen.height);
            let x = if f.anchor.x_pct.is_finite() {
                f.anchor.x_pct
            } else {
                0.
            };
            let y = if f.anchor.y_pct.is_finite() {
                f.anchor.y_pct
            } else {
                0.
            };
            f.anchor.x_pct = x.clamp(0., ((screen.width - f.size.w) / screen.width).max(0.));
            f.anchor.y_pct = y.clamp(
                0.,
                ((screen.height - if f.collapsed { 28. } else { f.size.h }) / screen.height)
                    .max(0.),
            );
            if f.portal_path.is_some() {
                f.items.clear();
            } else {
                f.items.retain(|id| seen_items.insert(id.clone()));
            }
        }
    }
}

pub fn capture(layout: &mut Layout, screens: &[Screen]) -> Result<(), String> {
    let topology = key(screens)?;
    if !layout.topology.active.is_empty() && layout.topology.active != topology {
        return Err("Refusing to save geometry to a different display topology".into());
    }
    fit(layout, screens);
    let mut reference = layout.monitors.clone();
    if let Some(previous) = layout.topology.profiles.get(&topology) {
        for (id, section) in &mut reference {
            for fence in &mut section.fences {
                let old = previous
                    .monitors
                    .get(id)
                    .and_then(|m| m.fences.iter().find(|f| f.id == fence.id));
                let original = previous
                    .reference
                    .get(id)
                    .and_then(|m| m.fences.iter().find(|f| f.id == fence.id));
                if let (Some(old), Some(original)) = (old, original) {
                    if old.anchor.x_pct == fence.anchor.x_pct
                        && old.anchor.y_pct == fence.anchor.y_pct
                        && old.size.w == fence.size.w
                        && old.size.h == fence.size.h
                        && old.dock == fence.dock
                        && old.collapsed == fence.collapsed
                    {
                        fence.anchor = original.anchor.clone();
                        fence.size = original.size.clone();
                    }
                }
            }
        }
    }
    let online: HashSet<_> = screens.iter().map(|s| s.id.as_str()).collect();
    for (monitor, section) in &layout.monitors {
        for f in &section.fences {
            let old = layout.topology.homes.get(&f.id);
            if old.is_none() || old.is_some_and(|home| online.contains(home.as_str())) {
                layout.topology.homes.insert(f.id.clone(), monitor.clone());
            }
        }
    }
    layout.topology.sequence = layout.topology.sequence.saturating_add(1);
    layout.topology.active = topology.clone();
    layout.topology.profiles.insert(
        topology.clone(),
        TopologyProfile {
            screens: screens.to_vec(),
            monitors: layout.monitors.clone(),
            reference,
            unassigned_fence_id: layout.unassigned_fence_id.clone(),
            used: layout.topology.sequence,
        },
    );
    while layout.topology.profiles.len() > 32 {
        let oldest = layout
            .topology
            .profiles
            .iter()
            .filter(|(k, _)| *k != &topology)
            .min_by_key(|(_, p)| p.used)
            .map(|(k, _)| k.clone());
        if let Some(oldest) = oldest {
            layout.topology.profiles.remove(&oldest);
        } else {
            break;
        }
    }
    Ok(())
}

pub fn transition(
    saved: &Layout,
    live: &Layout,
    current: &[Screen],
    next: &[Screen],
) -> Result<Layout, String> {
    let next_key = key(next)?;
    let mut candidate = saved.clone();
    if !current.is_empty() {
        candidate.monitors = live.monitors.clone();
        candidate.unassigned_fence_id = live.unassigned_fence_id.clone();
        capture(&mut candidate, current)?;
    } else if candidate.topology.profiles.is_empty() {
        candidate.topology.legacy = candidate.monitors.clone();
        for (id, m) in &candidate.monitors {
            for f in &m.fences {
                candidate
                    .topology
                    .homes
                    .insert(f.id.clone(), format!("legacy:{id}"));
            }
        }
    }
    // 档案只恢复几何；实体、标题、视图和图标归属始终来自最新布局。
    // 不能用旧屏幕组合的整份列表复活已删除栏或丢弃单屏期间的新建栏。
    let primary = next.iter().find(|s| s.primary).unwrap();
    let aliases: HashMap<_, _> = next
        .iter()
        .map(|s| (s.legacy.clone(), s.id.clone()))
        .collect();
    let connected: HashSet<_> = next.iter().map(|s| s.id.as_str()).collect();
    let mut geometry = HashMap::new();
    if let Some(profile) = candidate.topology.profiles.get(&next_key) {
        let reference = if profile.reference.is_empty() {
            &profile.monitors
        } else {
            &profile.reference
        };
        for (monitor, section) in reference {
            for f in &section.fences {
                geometry.insert(
                    f.id.clone(),
                    (monitor.clone(), f.anchor.clone(), f.size.clone()),
                );
            }
        }
    } else {
        for screen in next {
            if let Some(legacy) = candidate.topology.legacy.get(&screen.legacy) {
                for f in &legacy.fences {
                    if candidate.topology.homes.get(&f.id)
                        == Some(&format!("legacy:{}", screen.legacy))
                    {
                        geometry.insert(
                            f.id.clone(),
                            (screen.id.clone(), f.anchor.clone(), f.size.clone()),
                        );
                        candidate
                            .topology
                            .homes
                            .insert(f.id.clone(), screen.id.clone());
                    }
                }
            }
        }
    }
    let mut partitions: Vec<_> = candidate.monitors.iter().collect();
    partitions.sort_by_key(|(id, _)| (*id != &primary.id, (*id).clone()));
    let mut rebuilt: HashMap<String, MonitorLayout> = HashMap::new();
    let mut seen = HashSet::new();
    for (monitor, section) in partitions {
        for current in &section.fences {
            if !seen.insert(current.id.clone()) {
                continue;
            }
            let mut fence = current.clone();
            let remembered = geometry
                .get(&fence.id)
                .filter(|(id, _, _)| connected.contains(id.as_str()));
            let home = candidate
                .topology
                .homes
                .get(&fence.id)
                .filter(|id| connected.contains(id.as_str()));
            let current_monitor = aliases.get(monitor).unwrap_or(monitor);
            let target = if let Some((id, anchor, size)) = remembered {
                fence.anchor = anchor.clone();
                fence.size = size.clone();
                id.clone()
            } else if let Some(home) = home {
                home.clone()
            } else if connected.contains(current_monitor.as_str()) {
                current_monitor.clone()
            } else {
                primary.id.clone()
            };
            rebuilt.entry(target).or_default().fences.push(fence);
        }
    }
    candidate.monitors = rebuilt;
    let reference = candidate.monitors.clone();
    candidate.topology.active = next_key.clone();
    fit(&mut candidate, next);
    capture(&mut candidate, next)?;
    if let Some(profile) = candidate.topology.profiles.get_mut(&next_key) {
        profile.reference = reference;
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Anchor, FenceConfig, FenceSize};
    #[test]
    fn reconnect_preserves_new_fences_deletions_and_current_assignments() {
        let both = vec![screen("A", true), screen("B", false)];
        let one = vec![screen("A", true)];
        let mut layout = Layout::default();
        layout.monitors.insert(
            "A".into(),
            MonitorLayout {
                fences: vec![fence("default", "a")],
            },
        );
        layout.unassigned_fence_id = Some("default".into());
        layout.monitors.insert(
            "B".into(),
            MonitorLayout {
                fences: vec![fence("manual", "b")],
            },
        );
        capture(&mut layout, &both).unwrap();
        let mut single = transition(&layout, &layout, &both, &one).unwrap();
        let section = single.monitors.get_mut("A").unwrap();
        section.fences.retain(|f| f.id != "manual");
        let mut new = fence("new-work", "b");
        new.items.push("c".into());
        section.fences.push(new);
        let reconnected = transition(&single, &single, &one, &both).unwrap();
        let all: Vec<_> = reconnected
            .monitors
            .values()
            .flat_map(|m| m.fences.iter())
            .collect();
        assert!(!all.iter().any(|f| f.id == "manual"));
        assert_eq!(
            all.iter().find(|f| f.id == "new-work").unwrap().items,
            vec!["b", "c"]
        );
    }
    #[test]
    fn remembered_geometry_keeps_latest_title_view_and_item_order() {
        let both = vec![screen("A", true), screen("B", false)];
        let one = vec![screen("A", true)];
        let mut layout = Layout::default();
        layout.monitors.insert("A".into(), MonitorLayout::default());
        layout.monitors.insert(
            "B".into(),
            MonitorLayout {
                fences: vec![fence("work", "a")],
            },
        );
        capture(&mut layout, &both).unwrap();
        let mut single = transition(&layout, &layout, &both, &one).unwrap();
        let work = single
            .monitors
            .get_mut("A")
            .unwrap()
            .fences
            .iter_mut()
            .find(|f| f.id == "work")
            .unwrap();
        work.title = "renamed".into();
        work.view_mode = "details".into();
        work.items = vec!["b".into(), "a".into()];
        work.anchor.x_pct = 0.;
        work.size.w = 200.;
        let reconnected = transition(&single, &single, &one, &both).unwrap();
        let work = &reconnected.monitors["B"].fences[0];
        assert_eq!(work.title, "renamed");
        assert_eq!(work.view_mode, "details");
        assert_eq!(work.items, vec!["b", "a"]);
        assert_eq!(work.anchor.x_pct, 0.3);
        assert_eq!(work.size.w, 320.);
    }
    #[test]
    fn legacy_profile_does_not_resurrect_deleted_fence() {
        let mut layout = Layout::default();
        layout
            .monitors
            .insert("A|1920x1080".into(), MonitorLayout::default());
        layout.monitors.insert(
            "B|1920x1080".into(),
            MonitorLayout {
                fences: vec![fence("deleted", "b")],
            },
        );
        let one = vec![screen("A", true)];
        let both = vec![screen("A", true), screen("B", false)];
        let mut single = transition(&layout, &layout, &[], &one).unwrap();
        single.monitors.get_mut("A").unwrap().fences.clear();
        let reconnected = transition(&single, &single, &one, &both).unwrap();
        assert!(reconnected.monitors.values().all(|m| m.fences.is_empty()));
    }
    #[test]
    fn rotation_round_trip_preserves_reference_size_and_anchor() {
        let full = screen("A", true);
        let mut small = full.clone();
        small.width = 200.;
        small.height = 320.;
        small.scale = 2.;
        let mut l = Layout::default();
        l.monitors.insert(
            "A".into(),
            MonitorLayout {
                fences: vec![fence("f", "a")],
            },
        );
        capture(&mut l, &[full.clone()]).unwrap();
        let mut narrowed = transition(&l, &l, &[full.clone()], &[small.clone()]).unwrap();
        capture(&mut narrowed, &[small.clone()]).unwrap();
        let restored = transition(&narrowed, &narrowed, &[small], &[full]).unwrap();
        let f = &restored.monitors["A"].fences[0];
        assert_eq!(f.size.w, 320.);
        assert_eq!(f.anchor.x_pct, 0.3);
    }
    #[test]
    fn old_json_without_profiles_remains_readable() {
        let l: Layout = serde_json::from_value(
            serde_json::json!({"version":1,"monitors":{},"unassignedFenceId":null}),
        )
        .unwrap();
        assert!(l.topology.profiles.is_empty());
    }
    #[test]
    fn repeated_topology_changes_bound_retained_profiles() {
        let mut l = Layout::default();
        let mut previous = Vec::new();
        for n in 0..40 {
            let next = vec![screen(&format!("screen-{n}"), true)];
            l = transition(&l, &l, &previous, &next).unwrap();
            previous = next;
        }
        assert_eq!(l.topology.profiles.len(), 32);
        assert!(l.topology.profiles.contains_key(&l.topology.active));
    }
    fn screen(id: &str, primary: bool) -> Screen {
        Screen {
            id: id.into(),
            legacy: format!("{id}|1920x1080"),
            width: 1920.,
            height: 1040.,
            scale: 1.,
            x: if primary { 0 } else { -1920 },
            y: 0,
            primary,
        }
    }
    fn fence(id: &str, item: &str) -> FenceConfig {
        FenceConfig {
            id: id.into(),
            title: id.into(),
            anchor: Anchor {
                x_pct: 0.3,
                y_pct: 0.2,
            },
            size: FenceSize { w: 320., h: 260. },
            collapsed: false,
            items: vec![item.into()],
            view_mode: "icons".into(),
            dock: None,
            dock_style: None,
            portal_path: None,
            portal_sort: None,
        }
    }
    #[test]
    fn unplug_replug_restores_original_profile() {
        let both = vec![screen("A", true), screen("B", false)];
        let one = vec![screen("A", true)];
        let mut l = Layout::default();
        l.monitors.insert(
            "A".into(),
            MonitorLayout {
                fences: vec![fence("first", "a")],
            },
        );
        l.monitors.insert(
            "B".into(),
            MonitorLayout {
                fences: vec![fence("second", "b")],
            },
        );
        capture(&mut l, &both).unwrap();
        let single = transition(&l, &l, &both, &one).unwrap();
        assert_eq!(single.monitors["A"].fences.len(), 2);
        let restored = transition(&single, &single, &one, &both).unwrap();
        assert_eq!(restored.monitors["B"].fences[0].id, "second");
        assert_eq!(restored.monitors["B"].fences[0].anchor.x_pct, 0.3);
    }
    #[test]
    fn dpi_and_rotation_keep_identity_and_visible_geometry() {
        let mut s = screen("A", true);
        let mut l = Layout::default();
        l.monitors.insert(
            "A".into(),
            MonitorLayout {
                fences: vec![fence("f", "a")],
            },
        );
        capture(&mut l, &[s.clone()]).unwrap();
        let old = s.clone();
        s.width = 720.;
        s.height = 960.;
        s.scale = 1.5;
        let next = transition(&l, &l, &[old], &[s.clone()]).unwrap();
        assert_eq!(next.topology.active, key(&[s]).unwrap());
        assert!(next.monitors["A"].fences[0].anchor.x_pct <= 1.);
    }
    #[test]
    fn ambiguous_ids_are_rejected_without_mutating_saved() {
        let l = Layout::default();
        assert!(transition(&l, &l, &[], &[screen("A", true), screen("A", false)]).is_err());
        assert!(l.topology.profiles.is_empty());
    }
    #[test]
    fn identical_models_remain_distinct_and_order_independent() {
        let a = screen("serial-one", true);
        let b = screen("serial-two", false);
        assert_eq!(key(&[a.clone(), b.clone()]).unwrap(), key(&[b, a]).unwrap());
    }
    #[test]
    fn legacy_layout_migrates_without_losing_offline_fences() {
        let mut l = Layout::default();
        l.monitors.insert(
            "A|1920x1080".into(),
            MonitorLayout {
                fences: vec![fence("a", "a")],
            },
        );
        l.monitors.insert(
            "B|1920x1080".into(),
            MonitorLayout {
                fences: vec![fence("b", "b")],
            },
        );
        let one = transition(&l, &l, &[], &[screen("A", true)]).unwrap();
        let both = transition(
            &one,
            &one,
            &[screen("A", true)],
            &[screen("A", true), screen("B", false)],
        )
        .unwrap();
        assert_eq!(both.monitors["B"].fences[0].id, "b");
    }
}
