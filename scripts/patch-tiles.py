# V3-4: per-fence tile view mode
import sys

def patch(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        if old not in s:
            print('MISS in', path, ':', old[:80].replace('\n', '\\n'))
            sys.exit(1)
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8').write(s)
    print(path, 'ok')

# ---------- config/models.rs ----------
patch(r'D:\AI\workspace\s-light-mg\src-tauri\src\config\models.rs', [
('''#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FenceConfig {
    pub id: String,
    pub title: String,
    pub anchor: Anchor,
    pub size: FenceSize,
    pub collapsed: bool,
    pub items: Vec<String>,
}''',
'''#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FenceConfig {
    pub id: String,
    pub title: String,
    pub anchor: Anchor,
    pub size: FenceSize,
    pub collapsed: bool,
    pub items: Vec<String>,
    /// 视图模式："icons"（图标网格，默认）| "tiles"（平铺列表）
    #[serde(default = "default_view_mode")]
    pub view_mode: String,
}

pub fn default_view_mode() -> String {
    "icons".into()
}'''),
])

# ---------- native/model.rs: three constructors + tr key ----------
p = r'D:\AI\workspace\s-light-mg\src-tauri\src\native\model.rs'
s = open(p, encoding='utf-8').read()
n = s.count('collapsed: false,\n                items:')
s = s.replace('''                collapsed: false,
                items: Vec::new(),
            };''', '''                collapsed: false,
                items: Vec::new(),
                view_mode: crate::config::default_view_mode(),
            };''')
s = s.replace('''            collapsed: false,
            items,
        };''', '''            collapsed: false,
            items,
            view_mode: crate::config::default_view_mode(),
        };''')
s = s.replace('''                        collapsed: false,
                        items: Vec::new(),
                    };''', '''                        collapsed: false,
                        items: Vec::new(),
                        view_mode: crate::config::default_view_mode(),
                    };''')
s = s.replace('''        ("undo", true) => "撤销".into(),
        ("undo", false) => "Undo".into(),''', '''        ("undo", true) => "撤销".into(),
        ("undo", false) => "Undo".into(),
        ("tileView", true) => "平铺视图".into(),
        ("tileView", false) => "Tile view".into(),''')
open(p, 'w', encoding='utf-8').write(s)
print(p, 'ok')

# ---------- render.rs: metrics + tile drawing ----------
patch(r'D:\AI\workspace\s-light-mg\src-tauri\src\native\render.rs', [
('''/// 栅栏内容总高度（滚动 clamp 用）。
pub fn content_height(fence_w: f32, item_count: usize, icon: f32) -> f32 {
    let cols = grid_cols(fence_w, icon);
    let rows = item_count.div_ceil(cols);
    rows as f32 * cell_h(icon) + PAD * 2.0
}''',
'''/// 栅栏内容总高度（滚动 clamp 用）。
pub fn content_height(fence_w: f32, item_count: usize, icon: f32) -> f32 {
    let cols = grid_cols(fence_w, icon);
    let rows = item_count.div_ceil(cols);
    rows as f32 * cell_h(icon) + PAD * 2.0
}

/// 视图度量（V3-4）：图标网格 / 平铺列表两种模式的统一布局参数。
pub struct Metrics {
    pub cols: usize,
    pub cw: f32,
    pub ch: f32,
    pub icon: f32,
    pub tiles: bool,
}

pub fn metrics(fence_w: f32, icon: f32, tiles: bool) -> Metrics {
    let avail = (fence_w - PAD * 2.0).max(60.0);
    if tiles {
        let cols = (avail / 220.0).floor().max(1.0) as usize;
        Metrics {
            cols,
            cw: avail / cols as f32,
            ch: 40.0,
            icon: 24.0,
            tiles: true,
        }
    } else {
        let cw = cell_w(icon);
        Metrics {
            cols: (avail / cw).floor().max(1.0) as usize,
            cw,
            ch: cell_h(icon),
            icon,
            tiles: false,
        }
    }
}

pub fn cell_origin_m(
    fr: (f32, f32, f32, f32),
    idx: usize,
    scroll: f32,
    m: &Metrics,
) -> (f32, f32) {
    let col = idx % m.cols;
    let row = idx / m.cols;
    (
        fr.0 + PAD + col as f32 * m.cw,
        fr.1 + TITLEBAR_H + PAD + row as f32 * m.ch - scroll,
    )
}

pub fn content_height_m(item_count: usize, m: &Metrics) -> f32 {
    let rows = item_count.div_ceil(m.cols);
    rows as f32 * m.ch + PAD * 2.0
}'''),
('''pub struct FenceDraw<'a> {
    pub rect: (f32, f32, f32, f32),
    pub title: &'a str,
    pub collapsed: bool,
    pub scroll: f32,''',
'''pub struct FenceDraw<'a> {
    pub rect: (f32, f32, f32, f32),
    pub title: &'a str,
    pub collapsed: bool,
    pub tiles: bool,
    pub scroll: f32,'''),
('''    title_fmt: IDWriteTextFormat,
    label_fmt: IDWriteTextFormat,
    bitmaps: HashMap<String, ID2D1Bitmap>,
}''',
'''    title_fmt: IDWriteTextFormat,
    label_fmt: IDWriteTextFormat,
    tile_fmt: IDWriteTextFormat,
    bitmaps: HashMap<String, ID2D1Bitmap>,
}'''),
('''            let title_fmt = self.text_format(12.0, true, false, false)?;
            let label_fmt = self.text_format(11.0, false, true, true)?;
            Ok(Surface {
                mem_dc,
                dib,
                old,
                target,
                title_fmt,
                label_fmt,
                bitmaps: HashMap::new(),
            })''',
'''            let title_fmt = self.text_format(12.0, true, false, false)?;
            let label_fmt = self.text_format(11.0, false, true, true)?;
            let tile_fmt = self.text_format(11.0, false, false, false)?;
            Ok(Surface {
                mem_dc,
                dib,
                old,
                target,
                title_fmt,
                label_fmt,
                tile_fmt,
                bitmaps: HashMap::new(),
            })'''),
('''            let icon_sz = view.icon_size;
            let cw = cell_w(icon_sz);
            let ch = cell_h(icon_sz);
            for fence in &view.fences {''',
'''            for fence in &view.fences {
                let m = metrics(fence.rect.2, view.icon_size, fence.tiles);'''),
('''                for (idx, item) in fence.items.iter().enumerate() {
                    let (cx, cy) = cell_origin(fence.rect, idx, fence.scroll, icon_sz);
                    if cy + ch < fy + TITLEBAR_H || cy > fy + fh {
                        continue;
                    }
                    let cell = D2D_RECT_F {
                        left: cx,
                        top: cy,
                        right: cx + cw,
                        bottom: cy + ch - 4.0,
                    };''',
'''                for (idx, item) in fence.items.iter().enumerate() {
                    let (cx, cy) = cell_origin_m(fence.rect, idx, fence.scroll, &m);
                    if cy + m.ch < fy + TITLEBAR_H || cy > fy + fh {
                        continue;
                    }
                    let cell = D2D_RECT_F {
                        left: cx,
                        top: cy,
                        right: cx + m.cw,
                        bottom: cy + m.ch - 4.0,
                    };'''),
('''                        let e = item.anim;
                        let sz = icon_sz * (0.4 + 0.6 * e);
                        let ix = cx + (cw - sz) / 2.0;
                        let iy = cy + 4.0 + (icon_sz - sz) / 2.0;
                        let dest = D2D_RECT_F {
                            left: ix,
                            top: iy,
                            right: ix + sz,
                            bottom: iy + sz,
                        };''',
'''                        let e = item.anim;
                        let sz = m.icon * (0.4 + 0.6 * e);
                        let (ix, iy) = if m.tiles {
                            (cx + 8.0 + (m.icon - sz) / 2.0, cy + (m.ch - 4.0 - sz) / 2.0)
                        } else {
                            (cx + (m.cw - sz) / 2.0, cy + 4.0 + (m.icon - sz) / 2.0)
                        };
                        let dest = D2D_RECT_F {
                            left: ix,
                            top: iy,
                            right: ix + sz,
                            bottom: iy + sz,
                        };'''),
('''                    let name_w: Vec<u16> = item.name.encode_utf16().collect();
                    let label = D2D_RECT_F {
                        left: cx,
                        top: cy + icon_sz + 8.0,
                        right: cx + cw,
                        bottom: cy + icon_sz + 8.0 + 28.0,
                    };
                    t.DrawText(
                        &name_w,
                        &surface.label_fmt,
                        &label,
                        &text_b,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );''',
'''                    let name_w: Vec<u16> = item.name.encode_utf16().collect();
                    if m.tiles {
                        let label = D2D_RECT_F {
                            left: cx + 8.0 + m.icon + 8.0,
                            top: cy,
                            right: cx + m.cw - 6.0,
                            bottom: cy + m.ch - 4.0,
                        };
                        t.DrawText(
                            &name_w,
                            &surface.tile_fmt,
                            &label,
                            &text_b,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    } else {
                        let label = D2D_RECT_F {
                            left: cx,
                            top: cy + m.icon + 8.0,
                            right: cx + m.cw,
                            bottom: cy + m.icon + 8.0 + 28.0,
                        };
                        t.DrawText(
                            &name_w,
                            &surface.label_fmt,
                            &label,
                            &text_b,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }'''),
])

# ---------- native/mod.rs: call sites + menu ----------
patch(r'D:\AI\workspace\s-light-mg\src-tauri\src\native\mod.rs', [
# redraw FenceDraw
('''            fence_draws.push(render::FenceDraw {
                rect,
                title: &f.title,
                collapsed,
                scroll,''',
'''            fence_draws.push(render::FenceDraw {
                rect,
                title: &f.title,
                collapsed,
                tiles: f.view_mode == "tiles",
                scroll,'''),
# hit_test
('''            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            for (idx, id) in f.items.iter().enumerate() {
                let (cx, cy) = render::cell_origin(r, idx, scroll, self.icon_logical);
                if lx >= cx
                    && lx <= cx + render::cell_w(self.icon_logical)
                    && ly >= cy
                    && ly <= cy + render::cell_h(self.icon_logical) - 4.0
                {
                    return Hit::Item(f.id.clone(), id.clone());
                }
            }''',
'''            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let m = render::metrics(r.2, self.icon_logical, f.view_mode == "tiles");
            for (idx, id) in f.items.iter().enumerate() {
                let (cx, cy) = render::cell_origin_m(r, idx, scroll, &m);
                if lx >= cx && lx <= cx + m.cw && ly >= cy && ly <= cy + m.ch - 4.0 {
                    return Hit::Item(f.id.clone(), id.clone());
                }
            }'''),
# drop_info
('''            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let remaining: Vec<&String> =
                f.items.iter().filter(|i| !exclude.contains(*i)).collect();
            let icon = self.icon_logical;
            let mut index = remaining.len();
            for (visual_idx, _) in remaining.iter().enumerate() {
                let (cx, cy) = render::cell_origin(r, visual_idx, scroll, icon);
                if ly >= cy && ly <= cy + render::cell_h(icon) && lx <= cx + render::cell_w(icon) / 2.0 {''',
'''            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let remaining: Vec<&String> =
                f.items.iter().filter(|i| !exclude.contains(*i)).collect();
            let m = render::metrics(r.2, self.icon_logical, f.view_mode == "tiles");
            let mut index = remaining.len();
            for (visual_idx, _) in remaining.iter().enumerate() {
                let (cx, cy) = render::cell_origin_m(r, visual_idx, scroll, &m);
                if ly >= cy && ly <= cy + m.ch && lx <= cx + m.cw / 2.0 {'''),
# marquee
('''                        let icon = ui.icon_logical;
                        let mut hit = Vec::new();
                        for (idx, id) in f.items.iter().enumerate() {
                            let (cx, cy) = render::cell_origin(r, idx, scroll, icon);
                            if cx < rect.0 + rect.2
                                && cx + render::cell_w(icon) > rect.0
                                && cy < rect.1 + rect.3
                                && cy + render::cell_h(icon) > rect.1''',
'''                        let m =
                            render::metrics(r.2, ui.icon_logical, f.view_mode == "tiles");
                        let mut hit = Vec::new();
                        for (idx, id) in f.items.iter().enumerate() {
                            let (cx, cy) = render::cell_origin_m(r, idx, scroll, &m);
                            if cx < rect.0 + rect.2
                                && cx + m.cw > rect.0
                                && cy < rect.1 + rect.3
                                && cy + m.ch > rect.1'''),
# wheel
('''        let r = ui.model.fence_rect(f);
        let content = render::content_height(r.2, f.items.len(), ui.icon_logical);
        let body_h = r.3 - render::TITLEBAR_H;''',
'''        let r = ui.model.fence_rect(f);
        let m = render::metrics(r.2, ui.icon_logical, f.view_mode == "tiles");
        let content = render::content_height_m(f.items.len(), &m);
        let body_h = r.3 - render::TITLEBAR_H;'''),
# rename rect
('''        let icon = ui.icon_logical;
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
        ))''',
'''        let m = render::metrics(r.2, ui.icon_logical, f.view_mode == "tiles");
        let (cx, cy) = render::cell_origin_m(r, idx, scroll, &m);
        let scale = ui.win_by_hwnd(hwnd)?.spec.scale;
        let edit = if m.tiles {
            (cx + m.icon + 14.0, cy + 8.0, m.cw - m.icon - 22.0, 20.0)
        } else {
            (cx, cy + m.icon + 6.0, m.cw, 20.0)
        };
        Some((
            item.display_name.clone(),
            item_id,
            (
                (edit.0 * scale) as i32,
                (edit.1 * scale) as i32,
                (edit.2 * scale) as i32,
                (edit.3 * scale) as i32,
            ),
        ))'''),
# menu: params include tiles state
('''    let params = with_ui(|ui| {
        let fp = ui.fingerprint_of(hwnd)?;
        let collapsed = ui
            .model
            .monitors
            .get(&fp)?
            .iter()
            .find(|f| f.id == fence_id)
            .map(|f| f.collapsed)?;''',
'''    let params = with_ui(|ui| {
        let fp = ui.fingerprint_of(hwnd)?;
        let (collapsed, tiles) = ui
            .model
            .monitors
            .get(&fp)?
            .iter()
            .find(|f| f.id == fence_id)
            .map(|f| (f.collapsed, f.view_mode == "tiles"))?;'''),
('''        let lang = ui.model.lang.clone();
        Some((fp, collapsed, sx, sy, lang))
    })
    .flatten();
    let Some((fp, collapsed, sx, sy, lang)) = params else { return };''',
'''        let lang = ui.model.lang.clone();
        Some((fp, collapsed, tiles, sx, sy, lang))
    })
    .flatten();
    let Some((fp, collapsed, tiles, sx, sy, lang)) = params else { return };'''),
('''        // 预设大小子菜单（小/中/大）''',
'''        // 平铺视图开关（V3-4）
        let tile_view = to_wide(&model::tr(&lang, "tileView"));
        let tile_flags = if tiles {
            MF_STRING | windows::Win32::UI::WindowsAndMessaging::MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, tile_flags, 5, windows::core::PCWSTR(tile_view.as_ptr()));
        // 预设大小子菜单（小/中/大）'''),
('''            10 | 11 | 12 => {''',
'''            5 => {
                with_ui(|ui| {
                    if let Some(fences) = ui.model.monitors.get_mut(&fp) {
                        if let Some(f) = fences.iter_mut().find(|f| f.id == fence_id) {
                            f.view_mode = if f.view_mode == "tiles" {
                                "icons".into()
                            } else {
                                "tiles".into()
                            };
                        }
                    }
                    ui.persist(false);
                    ui.redraw_all();
                });
            }
            10 | 11 | 12 => {'''),
])
print('ALL OK')
