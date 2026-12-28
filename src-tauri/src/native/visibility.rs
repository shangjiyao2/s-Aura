//! 全局显隐意图由原生 UI 线程串行消费，Explorer 与栅栏共用同一状态。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DesktopMode {
    Original,
    Hidden,
    Native,
    Takeover,
    Unchanged,
}

pub(super) struct Visibility {
    pub visible: bool,
    restore_icons: bool,
}

impl Default for Visibility {
    fn default() -> Self { Self { visible: true, restore_icons: true } }
}

impl Visibility {
    pub fn toggle(&mut self, restore_icons: bool) {
        self.visible = !self.visible;
        if !self.visible { self.restore_icons = restore_icons; }
    }

    pub fn desktop_mode(&self, enabled: bool, onboarded: bool, automatic: bool, ready: bool) -> DesktopMode {
        if !enabled { return DesktopMode::Original; }
        if !onboarded { return DesktopMode::Unchanged; }
        if !self.visible {
            return if self.restore_icons { DesktopMode::Original } else { DesktopMode::Hidden };
        }
        if automatic { DesktopMode::Takeover }
        else if ready { DesktopMode::Native }
        else { DesktopMode::Original }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_clean_toggles_restore_native_icons_and_automatic_takeover() {
        for (automatic, shown) in [(false, DesktopMode::Native), (true, DesktopMode::Takeover)] {
            let mut state = Visibility::default();
            for _ in 0..50 {
                assert_eq!(state.desktop_mode(true, true, automatic, true), shown);
                state.toggle(false);
                // 后续重绘仍使用相同隐藏意图，不能重新显示 Explorer。
                for _ in 0..5 { assert_eq!(state.desktop_mode(true, true, automatic, true), DesktopMode::Hidden); }
                state.toggle(false);
                assert_eq!(state.desktop_mode(true, true, automatic, true), shown);
            }
        }
    }

    #[test]
    fn mixed_tray_and_clean_toggles_keep_the_hiding_actions_intent() {
        for automatic in [false, true] {
            let mut state = Visibility::default();
            let shown = if automatic { DesktopMode::Takeover } else { DesktopMode::Native };
            state.toggle(true);
            assert_eq!(state.desktop_mode(true, true, automatic, true), DesktopMode::Original);
            state.toggle(false);
            assert_eq!(state.desktop_mode(true, true, automatic, true), shown);
            state.toggle(false);
            assert_eq!(state.desktop_mode(true, true, automatic, true), DesktopMode::Hidden);
            state.toggle(true);
            assert_eq!(state.desktop_mode(true, true, automatic, true), shown);
        }
    }

    #[test]
    fn queued_concurrent_toggles_are_all_consumed_without_lost_updates() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let workers: Vec<_> = (0..4).map(|worker| {
            let sender = sender.clone();
            std::thread::spawn(move || for _ in 0..100 { sender.send(worker % 2 == 0).unwrap(); })
        }).collect();
        drop(sender);
        let mut state = Visibility::default();
        let mut count = 0;
        for restore_icons in receiver { state.toggle(restore_icons); count += 1; }
        for worker in workers { worker.join().unwrap(); }
        assert_eq!(count, 400);
        assert!(state.visible);
        assert_eq!(state.desktop_mode(true, true, false, true), DesktopMode::Native);
        state.toggle(false);
        assert!(!state.visible);
        assert_eq!(state.desktop_mode(true, true, false, true), DesktopMode::Hidden);
    }

    #[test]
    fn disabled_and_unready_desktops_restore_original_icons() {
        let mut state = Visibility::default();
        assert_eq!(state.desktop_mode(true, true, false, false), DesktopMode::Original);
        assert_eq!(state.desktop_mode(true, false, true, true), DesktopMode::Unchanged);
        state.toggle(false);
        assert_eq!(state.desktop_mode(false, true, false, true), DesktopMode::Original);
        state = Visibility::default();
        assert_eq!(state.desktop_mode(true, true, false, true), DesktopMode::Native);
    }
}
