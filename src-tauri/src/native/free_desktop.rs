//! Explorer 实际图标坐标：仅用于裁剪已归栏图标、排除空白手势与显式拖回桌面。

use std::collections::HashMap;

use crate::config::DesktopItem;
use crate::shell::DesktopSnapshot;
use super::interaction::{contains, Rect};

pub(super) const SOURCE: &str = "@desktop";

pub(super) struct Cell {
    pub id: String,
    pub rect: Rect,
}

pub(super) fn merge_items(items: &mut HashMap<String, DesktopItem>, snapshot: &DesktopSnapshot) {
    merge_matching_items(items, snapshot, |_| true);
}

pub(super) fn merge_matching_items(items: &mut HashMap<String, DesktopItem>, snapshot: &DesktopSnapshot, include: impl Fn(&str) -> bool) {
    let mut known: std::collections::HashSet<String> = items.keys().map(|id| id.to_ascii_lowercase()).collect();
    // 文件身份以当次目录枚举为准，旧坐标快照不能复活已删除文件。
    for item in snapshot.items.iter().filter(|item| item.kind == "virtual" && include(&item.id)) {
        if known.insert(item.id.to_ascii_lowercase()) { items.insert(item.id.clone(), item.clone()); }
    }
}

pub(super) fn position(snapshot: &DesktopSnapshot, id: &str) -> Option<(i32, i32)> {
    snapshot.positions.get(id).copied().or_else(|| snapshot.positions.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(id)).map(|(_, point)| *point))
}

/// 原版图标仍占据拖放区域；仅排除正在拖回桌面的条目自身。
pub(super) fn drop_areas(cells: Vec<Cell>, exclude: &[String]) -> Vec<Rect> {
    cells.into_iter().filter(|cell| !exclude.contains(&cell.id)).map(|cell| cell.rect).collect()
}

pub(super) fn cells(
    snapshot: &DesktopSnapshot,
    items: &HashMap<String, DesktopItem>,
    assigned: impl Fn(&str) -> bool,
    window: (i32, i32, i32, i32),
    scale: f32,
) -> Vec<Cell> {
    if !scale.is_finite() || scale <= 0.0 || snapshot.icon_size <= 0 { return Vec::new(); }
    let mut cells = Vec::new();
    for id in items.keys().filter(|id| !assigned(id)) {
        let Some((x, y)) = position(snapshot, id) else { continue };
        if !contains((window.0 as f32, window.1 as f32, window.2 as f32, window.3 as f32), x as f32, y as f32)
            || x == window.0 + window.2 || y == window.1 + window.3 { continue; }
        let icon = snapshot.icon_size as f32 / scale;
        let width = (snapshot.spacing.0 as f32 / scale).max(icon + 16.0);
        cells.push(Cell {
            id: id.clone(),
            // GetItemPosition 是图标图像左上角；区域还包含两侧与标签。
            rect: ((x - window.0) as f32 / scale - (width - icon) / 2.0, (y - window.1) as f32 / scale - 4.0,
                width,
                (snapshot.spacing.1 as f32 / scale).max(icon + 36.0)),
        });
    }
    cells.sort_by(|a, b| a.id.cmp(&b.id));
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str) -> DesktopItem { DesktopItem { id: id.into(), path: id.into(), kind: "file".into(), display_name: id.into(), ext: "txt".into(), is_broken: false, ..Default::default() } }

    #[test]
    fn actual_positions_preserve_negative_monitor_coordinates_and_dpi() {
        let snapshot = DesktopSnapshot { positions: [("A".into(), (-1800, 60)), ("B".into(), (50, 20))].into(), icon_size: 48, spacing: (96, 108), ..Default::default() };
        let items = [item("A"), item("B")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let cells = cells(&snapshot, &items, |_| false, (-1920, 0, 1920, 1080), 1.5);
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].id, "A");
        assert_eq!(cells[0].rect.0 + (cells[0].rect.2 - 32.0) / 2.0, 80.0);
        assert_eq!(cells[0].rect.1 + 4.0, 40.0);
        assert_eq!(cells[0].rect.2, 64.0);
    }

    #[test]
    fn native_icons_block_blank_drops_but_dragged_items_do_not_block_themselves() {
        let snapshot = DesktopSnapshot { positions: [("folder".into(), (-1800, 60)),
            ("dragged".into(), (-1650, 60))].into(), icon_size: 48, spacing: (96, 108), ..Default::default() };
        let items = [item("folder"), item("dragged")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let occupied = drop_areas(cells(&snapshot, &items, |_| false, (-1920, 0, 1920, 1080), 1.5),
            &["dragged".into()]);
        let window = (0.0, 0.0, 1280.0, 720.0);
        assert!(!super::super::interaction::is_blank_point((85.0, 45.0), window, &occupied));
        assert!(super::super::interaction::is_blank_point((185.0, 45.0), window, &occupied));
        assert!(super::super::interaction::is_blank_point((400.0, 200.0), window, &occupied));
    }
    #[test]
    fn assigned_and_unpositioned_items_never_appear_on_free_desktop() {
        let snapshot = DesktopSnapshot { positions: [("a".into(), (12, 20)), ("B".into(), (100, 20))].into(), icon_size: 32, spacing: (76, 76), ..Default::default() };
        let items = [item("A"), item("B"), item("missing")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let cells = cells(&snapshot, &items, |id| id == "B", (0, 0, 1920, 1080), 1.0);
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].id, "A");
        assert_eq!(cells[0].rect.0 + (cells[0].rect.2 - 32.0) / 2.0, 12.0);
    }

    #[test]
    fn manual_namespace_assignment_survives_enabled_mode_reload() {
        use super::super::model::Model;
        use crate::config::Layout;
        let id = "::{control-panel}";
        let mut virtual_item = item(id);
        virtual_item.kind = "virtual".into();
        let snapshot = DesktopSnapshot { items: vec![virtual_item.clone()], ..Default::default() };
        let initial = [(id.into(), virtual_item)].into();
        let mut model = Model::init_with_auto_arrange(&Layout::default(), &["P".into()], "P", (1920.0, 1080.0), &initial, &[], "en", false);
        let fence_id = model.create_fence("P", (0.0, 0.0, 320.0, 260.0), vec![id.into()]);
        let mut reloaded = HashMap::new();
        merge_matching_items(&mut reloaded, &snapshot, |id| model.is_assigned(id));
        model.auto_arrange = true;
        model.apply_items_changed(&[], &reloaded, &[]);
        assert!(model.is_assigned(id));
        assert!(model.monitors["P"].iter().find(|f| f.id == fence_id).unwrap().items.contains(&id.into()));
    }

    #[test]
    fn stale_position_snapshot_cannot_resurrect_deleted_files() {
        let mut namespace = item("::{control-panel}");
        namespace.kind = "virtual".into();
        let snapshot = DesktopSnapshot { items: vec![item("deleted-file"), namespace], ..Default::default() };
        let mut fresh = HashMap::new();
        merge_items(&mut fresh, &snapshot);
        assert!(!fresh.contains_key("deleted-file"));
        assert!(fresh.contains_key("::{control-panel}"));
    }
}
