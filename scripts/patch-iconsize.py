# One-shot patcher: wire icon-size setting through native UI (T7-7)
import io, sys

p = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\mod.rs'
s = open(p, encoding='utf-8').read()

def rep(old, new):
    global s
    if old not in s:
        print('MISS:', old[:60].replace('\n', '\\n'))
        sys.exit(1)
    s = s.replace(old, new)

rep('''    events: Receiver<NativeEvent>,
    icon_px: u32,
}''', '''    events: Receiver<NativeEvent>,
    icon_px: u32,
    icon_logical: f32,
    ext_drop: Option<String>,
}''')

rep('''            events,
            icon_px,
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));''', '''            events,
            icon_px,
            icon_logical,
            ext_drop: None,
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));''')

rep('''    let icon_px = (48.0 * primary_spec.scale).round() as u32;''',
    '''    let icon_logical = icon_size_of(&settings.icon_size);
    let icon_px = (icon_logical * primary_spec.scale).round() as u32;''')

rep('''fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}''', '''fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn icon_size_of(level: &str) -> f32 {
    match level {
        "small" => 32.0,
        "large" => 64.0,
        _ => 48.0,
    }
}''')

rep('''                highlight: drag_target.as_deref() == Some(f.id.as_str()),''',
    '''                highlight: drag_target.as_deref() == Some(f.id.as_str())
                    || self.ext_drop.as_deref() == Some(f.id.as_str()),''')

rep('''            style: &self.style,
            fences: fence_draws,
            marquee,''', '''            style: &self.style,
            icon_size: self.icon_logical,
            fences: fence_draws,
            marquee,''')

rep('''                let (cx, cy) = render::cell_origin(r, idx, scroll);
                if lx >= cx
                    && lx <= cx + render::CELL_W
                    && ly >= cy
                    && ly <= cy + render::CELL_H - 4.0
                {
                    return Hit::Item(f.id.clone(), id.clone());
                }''', '''                let (cx, cy) = render::cell_origin(r, idx, scroll, self.icon_logical);
                if lx >= cx
                    && lx <= cx + render::cell_w(self.icon_logical)
                    && ly >= cy
                    && ly <= cy + render::cell_h(self.icon_logical) - 4.0
                {
                    return Hit::Item(f.id.clone(), id.clone());
                }''')

rep('''            let mut index = remaining.len();
            for (visual_idx, _) in remaining.iter().enumerate() {
                let (cx, cy) = render::cell_origin(r, visual_idx, scroll);
                if ly >= cy && ly <= cy + render::CELL_H && lx <= cx + render::CELL_W / 2.0 {''',
'''            let icon = self.icon_logical;
            let mut index = remaining.len();
            for (visual_idx, _) in remaining.iter().enumerate() {
                let (cx, cy) = render::cell_origin(r, visual_idx, scroll, icon);
                if ly >= cy && ly <= cy + render::cell_h(icon) && lx <= cx + render::cell_w(icon) / 2.0 {''')

rep('''                        let mut hit = Vec::new();
                        for (idx, id) in f.items.iter().enumerate() {
                            let (cx, cy) = render::cell_origin(r, idx, scroll);
                            if cx < rect.0 + rect.2
                                && cx + render::CELL_W > rect.0
                                && cy < rect.1 + rect.3
                                && cy + render::CELL_H > rect.1''',
'''                        let icon = ui.icon_logical;
                        let mut hit = Vec::new();
                        for (idx, id) in f.items.iter().enumerate() {
                            let (cx, cy) = render::cell_origin(r, idx, scroll, icon);
                            if cx < rect.0 + rect.2
                                && cx + render::cell_w(icon) > rect.0
                                && cy < rect.1 + rect.3
                                && cy + render::cell_h(icon) > rect.1''')

rep('''        let content = render::content_height(r.2, f.items.len());''',
    '''        let content = render::content_height(r.2, f.items.len(), ui.icon_logical);''')

rep('''        let (cx, cy) = render::cell_origin(r, idx, scroll);
        let scale = ui.win_by_hwnd(hwnd)?.spec.scale;
        Some((
            item.display_name.clone(),
            item_id,
            (
                (cx * scale) as i32,
                ((cy + render::ICON + 6.0) * scale) as i32,
                (render::CELL_W * scale) as i32,
                (20.0 * scale) as i32,
            ),
        ))''', '''        let icon = ui.icon_logical;
        let (cx, cy) = render::cell_origin(r, idx, scroll, icon);
        let scale = ui.win_by_hwnd(hwnd)?.spec.scale;
        Some((
            item.display_name.clone(),
            item_id,
            (
                (cx * scale) as i32,
                ((cy + icon + 6.0) * scale) as i32,
                (render::cell_w(icon) * scale) as i32,
                (20.0 * scale) as i32,
            ),
        ))''')

rep('''                NativeEvent::Settings(s) => {
                    self.style = SceneStyle {
                        opacity: s.opacity,
                        solid: s.style == "solid",
                        dark: s.theme_mode != "light",
                    };
                    self.snap_grid = s.snap_grid;
                    self.model.lang = effective_lang(&s.language);
                    self.refresh_items(s.manage_system_icons);
                    layout_changed = true;
                }''', '''                NativeEvent::Settings(s) => {
                    self.style = SceneStyle {
                        opacity: s.opacity,
                        solid: s.style == "solid",
                        dark: s.theme_mode != "light",
                    };
                    self.snap_grid = s.snap_grid;
                    self.model.lang = effective_lang(&s.language);
                    let new_icon = icon_size_of(&s.icon_size);
                    if (new_icon - self.icon_logical).abs() > 0.1 {
                        self.icon_logical = new_icon;
                        let scale = self
                            .windows
                            .first()
                            .map(|w| w.spec.scale)
                            .unwrap_or(1.0);
                        self.icon_px = (new_icon * scale).round() as u32;
                        self.icons.clear();
                        for surface in self.surfaces.values_mut() {
                            surface.clear_bitmaps();
                        }
                    }
                    self.refresh_items(s.manage_system_icons);
                    layout_changed = true;
                }''')

open(p, 'w', encoding='utf-8').write(s)
print('mod.rs icon-size wired OK')
