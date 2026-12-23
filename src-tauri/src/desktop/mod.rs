//! 桌面集成层（架构文档 §3）：图标层接管、栅栏窗口驻留、点击穿透。

pub mod click_through;
pub mod fences;
pub mod hit_test;
pub mod icons_layer;
pub mod window_layer;
pub(crate) mod monitors;

/// 显示通知不一定意味着屏幕配置变化；枚举顺序变化也不应重建窗口。
pub(crate) fn same_monitor_layout(
    previous: &[crate::config::MonitorInfo],
    next: &[crate::config::MonitorInfo],
) -> bool {
    if previous.is_empty() || previous.len() != next.len() {
        return false;
    }
    let mut previous: Vec<_> = previous.iter().collect();
    let mut next: Vec<_> = next.iter().collect();
    previous.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    next.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    previous.iter().zip(next).all(|(a, b)| {
        a.id == b.id
            && a.fingerprint == b.fingerprint
            && a.x == b.x
            && a.y == b.y
            && a.width == b.width
            && a.height == b.height
            && a.scale_factor == b.scale_factor
            && a.is_primary == b.is_primary
    })
}

#[cfg(test)]
mod tests {
    use super::same_monitor_layout;
    use crate::config::MonitorInfo;

    fn monitor(id: &str, x: i32, primary: bool) -> MonitorInfo {
        MonitorInfo {
            id: id.into(),
            fingerprint: format!("{id}|1920x1080"),
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: primary,
        }
    }

    #[test]
    fn unchanged_display_notifications_and_enumeration_order_do_not_rebuild() {
        let previous = [monitor("P", 0, true), monitor("S", -1920, false)];
        let next = [monitor("S", -1920, false), monitor("P", 0, true)];
        assert!(same_monitor_layout(&previous, &previous));
        assert!(same_monitor_layout(&previous, &next));
    }

    #[test]
    fn every_screen_configuration_change_requires_rebuild() {
        let original = monitor("P", 0, true);
        let changes: [fn(&mut MonitorInfo); 8] = [
            |m| m.id = "replacement".into(),
            |m| m.fingerprint = "replacement|1920x1080".into(),
            |m| m.x = -1920,
            |m| m.y = -1080,
            |m| m.width = 2560,
            |m| m.height = 1440,
            |m| m.scale_factor = 1.5,
            |m| m.is_primary = false,
        ];
        for change in changes {
            let mut next = original.clone();
            change(&mut next);
            assert!(!same_monitor_layout(std::slice::from_ref(&original), &[next]));
        }
    }

    #[test]
    fn monitor_connection_changes_and_missing_active_windows_require_rebuild() {
        let primary = monitor("P", 0, true);
        let secondary = monitor("S", -1920, false);
        assert!(!same_monitor_layout(std::slice::from_ref(&primary), &[primary.clone(), secondary.clone()]));
        assert!(!same_monitor_layout(&[primary.clone(), secondary], std::slice::from_ref(&primary)));
        assert!(!same_monitor_layout(&[], &[primary]));
        assert!(!same_monitor_layout(&[], &[]));
    }

    #[test]
    fn switching_primary_monitor_without_moving_screens_requires_rebuild() {
        let previous = [monitor("P", 0, true), monitor("S", -1920, false)];
        let next = [monitor("P", 0, false), monitor("S", -1920, true)];
        assert!(!same_monitor_layout(&previous, &next));
    }
}
