//! 原生条目视图与交互的纯逻辑：绘制、命中、框选和操作载荷共用同一身份序列。

use std::collections::HashMap;

use super::render::{self, Metrics};
use crate::config::{DesktopItem, FenceConfig};

pub(super) type Rect = (f32, f32, f32, f32);

/// 传送门没有 Ready 内容时必须为空，不能回落到桌面快照或持久化 items。
pub(super) fn display_items<'a>(
    fence: &FenceConfig,
    desktop: &'a HashMap<String, DesktopItem>,
    portal_items: Option<&'a [DesktopItem]>,
) -> Vec<&'a DesktopItem> {
    if fence.portal_path.is_some() {
        portal_items.unwrap_or(&[]).iter().collect()
    } else {
        fence
            .items
            .iter()
            .filter_map(|id| desktop.get(id))
            .collect()
    }
}

/// 校验选区所属栏及当前内容；保留用户显式 Ctrl 多选后的顺序和跨滚动选区。
pub(super) fn selection_items<'a>(
    fence: Option<&FenceConfig>,
    selected_fence: Option<&str>,
    selection: &[String],
    desktop: &'a HashMap<String, DesktopItem>,
    portal_items: Option<&'a [DesktopItem]>,
    active: bool,
) -> Vec<&'a DesktopItem> {
    let Some(fence) =
        fence.filter(|f| active && !f.collapsed && selected_fence == Some(f.id.as_str()))
    else {
        return Vec::new();
    };
    let items = display_items(fence, desktop, portal_items);
    selection
        .iter()
        .filter_map(|id| items.iter().copied().find(|it| &it.id == id))
        .collect()
}

pub(super) fn clear_selection_for_fence(
    fence_id: &str,
    selected_fence: &mut Option<String>,
    selection: &mut Vec<String>,
) -> bool {
    if selected_fence.as_deref() != Some(fence_id) {
        return false;
    }
    *selected_fence = None;
    selection.clear();
    true
}

pub(super) fn contains(rect: Rect, x: f32, y: f32) -> bool {
    x >= rect.0 && x <= rect.0 + rect.2 && y >= rect.1 && y <= rect.1 + rect.3
}

/// 键盘焦点独立于多选；边界不循环，避免一次方向键跨到另一端。
pub(super) fn focus_target(items: &[&DesktopItem], current: Option<&str>, delta: isize) -> Option<String> {
    if items.is_empty() { return None; }
    let current = current.and_then(|id| items.iter().position(|item| item.id == id));
    let index = current.map(|index| index.saturating_add_signed(delta).min(items.len() - 1)).unwrap_or(0);
    Some(items[index].id.clone())
}

pub(super) fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.0.max(b.0);
    let y = a.1.max(b.1);
    let right = (a.0 + a.2).min(b.0 + b.2);
    let bottom = (a.1 + a.3).min(b.1 + b.3);
    (right > x && bottom > y).then_some((x, y, right - x, bottom - y))
}

/// 与 Renderer 的 body 裁剪一致，并限制在当前窗口实际可见范围内。
pub(super) fn body_viewport(rect: Rect, collapsed: bool, window: Rect) -> Option<Rect> {
    if collapsed {
        return None;
    }
    intersect(
        (
            rect.0,
            rect.1 + render::TITLEBAR_H,
            rect.2,
            rect.3 - render::TITLEBAR_H,
        ),
        window,
    )
}

pub(super) fn visible_cell(
    rect: Rect,
    index: usize,
    scroll: f32,
    metrics: &Metrics,
    viewport: Rect,
) -> Option<Rect> {
    let (x, y) = render::cell_origin_m(rect, index, scroll, metrics);
    intersect((x, y, metrics.cw, metrics.ch - 4.0), viewport)
}

pub(super) fn hit_item<'a>(
    items: &[&'a DesktopItem],
    rect: Rect,
    scroll: f32,
    metrics: &Metrics,
    viewport: Rect,
    point: (f32, f32),
) -> Option<&'a DesktopItem> {
    items.iter().enumerate().find_map(|(index, item)| {
        visible_cell(rect, index, scroll, metrics, viewport)
            .filter(|cell| contains(*cell, point.0, point.1))
            .map(|_| *item)
    })
}

pub(super) fn marquee_items(
    items: &[&DesktopItem],
    rect: Rect,
    scroll: f32,
    metrics: &Metrics,
    viewport: Rect,
    marquee: Rect,
) -> Vec<String> {
    let Some(area) = intersect(marquee, viewport) else {
        return Vec::new();
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            visible_cell(rect, index, scroll, metrics, viewport)
                .and_then(|cell| intersect(cell, area))
                .map(|_| item.id.clone())
        })
        .collect()
}

/// 占位栏、折叠标题和收纳条仍然占据空间，不能解释为可导入文件的裸桌面。
pub(super) fn is_blank_point(point: (f32, f32), window: Rect, occupied: &[Rect]) -> bool {
    contains(window, point.0, point.1)
        && !occupied
            .iter()
            .any(|rect| contains(*rect, point.0, point.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Anchor, FenceSize};

    fn item(id: &str) -> DesktopItem {
        DesktopItem {
            id: id.into(),
            path: id.into(),
            display_name: id.into(),
            kind: "file".into(),
            ext: "txt".into(),
            is_broken: false,
            ..DesktopItem::default()
        }
    }

    fn fence(ids: &[&str]) -> FenceConfig {
        FenceConfig {
            id: "fence".into(),
            title: "Fence".into(),
            anchor: Anchor {
                x_pct: 0.0,
                y_pct: 0.0,
            },
            size: FenceSize { w: 320.0, h: 120.0 },
            collapsed: false,
            items: ids.iter().map(|id| (*id).into()).collect(),
            view_mode: "icons".into(),
            dock: None,
            dock_style: None,
            portal_path: None,
            portal_sort: None,
        }
    }

    #[test]
    fn stale_ids_share_the_same_draw_hit_and_marquee_order() {
        let desktop: HashMap<_, _> = [item("B"), item("C")]
            .into_iter()
            .map(|it| (it.id.clone(), it))
            .collect();
        let f = fence(&["missing", "B", "C"]);
        let items = display_items(&f, &desktop, None);
        assert_eq!(
            items.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(),
            ["B", "C"]
        );
        let rect = (100.0, 100.0, 320.0, 120.0);
        let viewport = body_viewport(rect, false, (0.0, 0.0, 1920.0, 1080.0)).unwrap();
        let m = render::metrics(rect.2, 48.0, false);
        let (x, y) = render::cell_origin_m(rect, 1, 0.0, &m);
        assert_eq!(
            hit_item(&items, rect, 0.0, &m, viewport, (x + 10.0, y + 10.0))
                .unwrap()
                .id,
            "C"
        );
        assert_eq!(
            marquee_items(
                &items,
                rect,
                0.0,
                &m,
                viewport,
                (x + 1.0, y + 1.0, 10.0, 10.0)
            ),
            ["C"]
        );
    }

    #[test]
    fn portal_without_ready_contents_never_falls_back_to_desktop_items() {
        let desktop: HashMap<_, _> = [item("old")]
            .into_iter()
            .map(|it| (it.id.clone(), it))
            .collect();
        let mut f = fence(&["old"]);
        f.portal_path = Some("new-folder".into());
        assert!(display_items(&f, &desktop, None).is_empty());
        assert!(selection_items(
            Some(&f),
            Some("fence"),
            &["old".into()],
            &desktop,
            None,
            true
        )
        .is_empty());
        let loaded = vec![item("new")];
        assert_eq!(display_items(&f, &desktop, Some(&loaded))[0].id, "new");
    }

    #[test]
    fn selections_require_the_same_live_visible_fence() {
        let desktop: HashMap<_, _> = [item("A"), item("B")]
            .into_iter()
            .map(|it| (it.id.clone(), it))
            .collect();
        let mut f = fence(&["A", "B"]);
        let selected = vec!["B".into(), "missing".into(), "A".into()];
        assert_eq!(
            selection_items(Some(&f), Some("fence"), &selected, &desktop, None, true)
                .iter()
                .map(|it| it.id.as_str())
                .collect::<Vec<_>>(),
            ["B", "A"]
        );
        assert!(selection_items(None, Some("fence"), &selected, &desktop, None, true).is_empty());
        assert!(selection_items(
            Some(&f),
            Some("deleted-fence"),
            &selected,
            &desktop,
            None,
            true
        )
        .is_empty());
        assert!(
            selection_items(Some(&f), Some("fence"), &selected, &desktop, None, false).is_empty()
        );
        f.collapsed = true;
        assert!(
            selection_items(Some(&f), Some("fence"), &selected, &desktop, None, true).is_empty()
        );
    }

    #[test]
    fn model_delete_and_convert_reject_old_payloads_even_if_desktop_items_remain() {
        use super::super::model::Model;
        use crate::config::Layout;
        let desktop: HashMap<_, _> = [item("A")]
            .into_iter()
            .map(|it| (it.id.clone(), it))
            .collect();
        for convert in [false, true] {
            let mut model = Model::init(
                &Layout::default(),
                &["primary".into()],
                "primary",
                (1920.0, 1080.0),
                &desktop,
                &[],
                "en-US",
            );
            let id = model.create_fence("primary", (0.0, 0.0, 320.0, 260.0), vec!["A".into()]);
            let selection = vec!["A".into()];
            let original = model.monitors["primary"].iter().find(|f| f.id == id);
            assert_eq!(
                selection_items(original, Some(&id), &selection, &desktop, None, true).len(),
                1
            );
            if convert {
                assert!(model
                    .convert_to_portal("primary", &id, "folder".into())
                    .is_some());
            } else {
                assert!(model.delete_fence("primary", &id).is_some());
            }
            let current = model.monitors["primary"].iter().find(|f| f.id == id);
            assert!(desktop.contains_key("A"));
            assert!(
                selection_items(current, Some(&id), &selection, &desktop, None, true).is_empty()
            );
        }
    }

    #[test]
    fn structural_change_clears_only_the_affected_selection() {
        let mut owner = Some("fence".into());
        let mut selected = vec!["A".into()];
        assert!(!clear_selection_for_fence(
            "other",
            &mut owner,
            &mut selected
        ));
        assert_eq!(selected, ["A"]);
        assert!(clear_selection_for_fence(
            "fence",
            &mut owner,
            &mut selected
        ));
        assert!(owner.is_none() && selected.is_empty());
    }

    #[test]
    fn marquee_outside_each_edge_cannot_add_invisible_rows() {
        let storage: Vec<_> = (0..40).map(|i| item(&i.to_string())).collect();
        let items: Vec<_> = storage.iter().collect();
        let rect = (100.0, 100.0, 320.0, 120.0);
        let viewport = body_viewport(rect, false, (0.0, 0.0, 1920.0, 1080.0)).unwrap();
        let m = render::metrics(rect.2, 48.0, false);
        let below = marquee_items(
            &items,
            rect,
            0.0,
            &m,
            viewport,
            (106.0, 140.0, 306.0, 360.0),
        );
        assert_eq!(below, ["0", "1", "2", "3"]);
        for scroll in [0.0, 88.0, 130.0] {
            let full = marquee_items(
                &items,
                rect,
                scroll,
                &m,
                viewport,
                (-100.0, -100.0, 1000.0, 1000.0),
            );
            assert!(full.len() <= 8);
            for area in [
                (-100.0, 140.0, 220.0, 40.0),
                (390.0, 140.0, 300.0, 40.0),
                (120.0, -100.0, 80.0, 280.0),
                (120.0, 180.0, 80.0, 400.0),
            ] {
                for id in marquee_items(&items, rect, scroll, &m, viewport, area) {
                    assert!(full.contains(&id));
                }
            }
        }
    }

    #[test]
    fn marquee_respects_tile_rows_partial_visibility_and_window_clip() {
        let storage: Vec<_> = (0..10).map(|i| item(&i.to_string())).collect();
        let items: Vec<_> = storage.iter().collect();
        let rect = (100.0, 100.0, 320.0, 120.0);
        let m = render::metrics(rect.2, 48.0, true);
        let viewport = body_viewport(rect, false, (0.0, 0.0, 1920.0, 180.0)).unwrap();
        assert_eq!(
            marquee_items(&items, rect, 40.0, &m, viewport, (0.0, 0.0, 1000.0, 1000.0)),
            ["0", "1", "2"]
        );
        assert!(hit_item(&items, rect, 40.0, &m, viewport, (110.0, 185.0)).is_none());
        assert!(body_viewport(rect, true, (0.0, 0.0, 1920.0, 1080.0)).is_none());
        assert!(intersect((0.0, 0.0, 10.0, 10.0), (10.0, 0.0, 10.0, 10.0)).is_none());
    }

    #[test]
    fn occupied_portal_title_strip_and_toast_are_not_blank_drop_points() {
        let window = (0.0, 0.0, 1920.0, 1080.0);
        let occupied = [
            (100.0, 100.0, 320.0, 260.0),
            (600.0, 100.0, 320.0, 28.0),
            (0.0, 400.0, 8.0, 260.0),
            (1500.0, 950.0, 320.0, 44.0),
        ];
        for point in [
            (150.0, 200.0),
            (650.0, 110.0),
            (4.0, 500.0),
            (1600.0, 960.0),
            (-1.0, 100.0),
        ] {
            assert!(!is_blank_point(point, window, &occupied));
        }
        assert!(is_blank_point((1000.0, 500.0), window, &occupied));
    }

    #[test]
    fn keyboard_focus_uses_display_order_without_changing_selection() {
        let storage = [item("a"), item("b"), item("c")];
        let items: Vec<_> = storage.iter().collect();
        assert_eq!(focus_target(&items, None, 1).as_deref(), Some("a"));
        assert_eq!(focus_target(&items, Some("a"), 1).as_deref(), Some("b"));
        assert_eq!(focus_target(&items, Some("c"), 1).as_deref(), Some("c"));
        assert_eq!(focus_target(&items, Some("a"), -1).as_deref(), Some("a"));
        assert_eq!(focus_target(&items, Some("missing"), -1).as_deref(), Some("a"));
        assert!(focus_target(&[], None, 1).is_none());
    }

    #[test]
    fn details_hit_and_marquee_match_single_row_layout() {
        let storage = [item("a"), item("b"), item("c")];
        let items: Vec<_> = storage.iter().collect();
        let rect = (10.0, 20.0, 320.0, 160.0);
        let viewport = body_viewport(rect, false, (0.0, 0.0, 640.0, 480.0)).unwrap();
        let metrics = render::metrics_for_mode(rect.2, 48.0, "details");
        let hit = hit_item(&items, rect, 0.0, &metrics, viewport, (100.0, 111.0)).unwrap();
        assert_eq!(hit.id, "b");
        assert_eq!(marquee_items(&items, rect, 0.0, &metrics, viewport, (50.0, 106.0, 240.0, 20.0)), ["b"]);
    }
}
