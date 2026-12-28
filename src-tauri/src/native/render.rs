//! D2D + DirectWrite + DIB + UpdateLayeredWindow 渲染管线（T7-2 持久化表面版）。

use std::collections::{HashMap, HashSet};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER,
    BLENDFUNCTION, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, UpdateLayeredWindow, ULW_ALPHA};

use super::{IconRaw, SceneStyle};

pub const TITLEBAR_H: f32 = 28.0;
pub const RADIUS: f32 = 8.0;
pub const PAD: f32 = 6.0;
const MAX_GPU_BITMAP_ENTRIES: usize = 256;
const MAX_GPU_BITMAP_BYTES: usize = 16 * 1024 * 1024;

pub type Rect = (f32, f32, f32, f32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleAction { More, Collapse }

#[derive(Debug, Clone, Copy)]
pub struct TitleLayout {
    pub title: Rect,
    pub more: Rect,
    pub collapse: Option<Rect>,
    pub badge: Option<Rect>,
}

/// 标题绘制和按钮命中共用布局；窄栏只保留更多入口，标题不会随悬停跳动。
pub fn title_layout(rect: Rect, portal: bool, badge: bool) -> TitleLayout {
    let (x, y, width, _) = rect;
    let width = width.max(0.0);
    let more = (x + (width - 26.0).max(0.0), y + 3.0, 22.0_f32.min(width), 22.0);
    let collapse = (width >= 2.0 * 22.0 + 2.0 + 3.0 * 12.0 + 26.0)
        .then_some((x + width - 52.0, y + 3.0, 22.0, 22.0));
    let actions = if collapse.is_some() { 56.0 } else { 30.0 };
    let badge = (badge && width >= 230.0).then_some((x + width - actions - 42.0, y + 6.0, 36.0, 16.0));
    let left: f32 = if portal || width >= 120.0 { 32.0 } else { 10.0 };
    let right = actions + if badge.is_some() { 42.0 } else { 0.0 };
    let title = (x + left.min(width), y, (width - left - right).max(0.0), TITLEBAR_H);
    TitleLayout { title, more, collapse, badge }
}

pub fn title_action_at(rect: Rect, portal: bool, badge: bool, x: f32, y: f32) -> Option<TitleAction> {
    let layout = title_layout(rect, portal, badge);
    let contains = |r: Rect| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
    if contains(layout.more) { Some(TitleAction::More) }
    else if layout.collapse.is_some_and(contains) { Some(TitleAction::Collapse) }
    else { None }
}

fn detail_columns(width: f32) -> (bool, bool, bool) {
    (width >= 420.0, width >= 520.0, width >= 620.0)
}

/// 单元格尺寸随图标档位（32/48/64）缩放。
pub fn cell_w(icon: f32) -> f32 {
    icon + 28.0
}
pub fn cell_h(icon: f32) -> f32 {
    icon + 40.0
}

/// 视图度量（V3-4）：图标网格 / 平铺列表两种模式的统一布局参数。
pub struct Metrics {
    pub cols: usize,
    pub cw: f32,
    pub ch: f32,
    pub icon: f32,
    pub tiles: bool,
    pub details: bool,
}

pub fn metrics(fence_w: f32, icon: f32, tiles: bool) -> Metrics {
    metrics_for_mode(fence_w, icon, if tiles { "tiles" } else { "icons" })
}

pub fn metrics_for_mode(fence_w: f32, icon: f32, mode: &str) -> Metrics {
    let avail = (fence_w - PAD * 2.0).max(60.0);
    if mode == "details" {
        Metrics { cols: 1, cw: avail, ch: 48.0, icon: 24.0, tiles: true, details: true }
    } else if mode == "tiles" {
        let cols = (avail / 220.0).floor().max(1.0) as usize;
        Metrics {
            cols,
            cw: avail / cols as f32,
            ch: 40.0,
            icon: 24.0,
            tiles: true,
            details: false,
        }
    } else {
        let cw = cell_w(icon);
        Metrics {
            cols: (avail / cw).floor().max(1.0) as usize,
            cw,
            ch: cell_h(icon),
            icon,
            tiles: false,
            details: false,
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
}

// ---------- 绘制视图数据 ----------

pub struct ItemDraw<'a> {
    /// 飞入动画进度 0..1（1=无动画）
    pub anim: f32,
    pub id: &'a str,
    pub name: &'a str,
    pub icon: Option<&'a IconRaw>,
    pub hovered: bool,
    pub selected: bool,
    pub focused: bool,
    pub busy: bool,
    pub error: bool,
    pub kind: &'a str,
    pub ext: &'a str,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

pub struct FenceDraw<'a> {
    pub rect: (f32, f32, f32, f32),
    pub title: &'a str,
    pub collapsed: bool,
    pub tiles: bool,
    pub details: bool,
    pub scroll: f32,
    pub items: Vec<ItemDraw<'a>>,
    /// 拖拽落靶高亮
    pub highlight: bool,
    /// 贴边收起态的抓手指示条（v1.1）
    pub grip: Option<(f32, f32, f32, f32)>,
    /// v1.2 传送门栏：标题前绘制文件夹徽标
    pub portal: bool,
    /// v1.2 内容区占位文案（文件夹不可用/加载中），Some 时不绘制条目
    pub overlay: Option<&'a str>,
    /// v1.2 标题栏右侧角标（"500+" 截断提示）
    pub badge: Option<&'a str>,
}

pub struct GhostDraw<'a> {
    pub icon: Option<&'a IconRaw>,
    pub count: usize,
    pub pos: (f32, f32),
}

pub struct ToastDraw<'a> {
    pub msg: &'a str,
    pub undo: &'a str,
    /// 逻辑坐标（供命中测试同源使用）
    pub rect: (f32, f32, f32, f32),
    pub undo_rect: (f32, f32, f32, f32),
}

pub struct DrawView<'a> {
    pub win_pos: (i32, i32),
    pub win_size: (i32, i32),
    #[allow(dead_code)]
    pub scale: f32,
    pub style: &'a SceneStyle,
    pub icon_size: f32,
    pub fences: Vec<FenceDraw<'a>>,
    pub marquee: Option<(f32, f32, f32, f32)>,
    pub ghost: Option<GhostDraw<'a>>,
    pub toast: Option<ToastDraw<'a>>,
    /// v1.1.1 拖动触边预反馈：贴边目标边的提示带矩形
    pub edge_hint: Option<(f32, f32, f32, f32)>,
    /// FIX-024：外部拖拽命中帷幕——全窗铺近透明像素（alpha≈2/255，肉眼不可见），
    /// 使桌面裸露区对 OLE WindowFromPoint 可命中（ULW 按像素 alpha 命中）
    pub hit_veil: bool,
}

// ---------- 渲染器与持久化表面 ----------

pub struct Renderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
}

pub struct Surface {
    mem_dc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    target: ID2D1DCRenderTarget,
    title_fmt: IDWriteTextFormat,
    fence_title_fmt: IDWriteTextFormat,
    label_fmt: IDWriteTextFormat,
    tile_fmt: IDWriteTextFormat,
    bitmaps: HashMap<String, CachedBitmap>,
    bitmap_bytes: usize,
    bitmap_epoch: u64,
}

struct CachedBitmap { bitmap: ID2D1Bitmap, bytes: usize, used: u64 }

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.dib.0));
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

impl Surface {
    /// 图标尺寸切换后清空位图缓存（与 D2D target 绑定，需按 surface 清理）。
    pub fn clear_bitmaps(&mut self) {
        self.bitmaps.clear();
        self.bitmap_bytes = 0;
    }

    pub fn retain_bitmaps(&mut self, ids: &HashSet<String>) {
        self.bitmaps.retain(|id, _| ids.contains(id));
        self.bitmap_bytes = self.bitmaps.values().map(|entry| entry.bytes).sum();
    }

    fn remove_bitmap(&mut self, id: &str) {
        if let Some(entry) = self.bitmaps.remove(id) {
            self.bitmap_bytes = self.bitmap_bytes.saturating_sub(entry.bytes);
        }
    }

    fn bitmap(&mut self, id: &str, icon: &IconRaw) -> Option<ID2D1Bitmap> {
        self.bitmap_epoch = self.bitmap_epoch.wrapping_add(1);
        if let Some(entry) = self.bitmaps.get_mut(id) {
            entry.used = self.bitmap_epoch;
            return Some(entry.bitmap.clone());
        }
        let bytes = (icon.w as usize).checked_mul(icon.h as usize)?.checked_mul(4)?;
        if icon.w == 0 || icon.h == 0 || bytes > MAX_GPU_BITMAP_BYTES || icon.bgra.len() < bytes { return None; }
        while self.bitmaps.len() >= MAX_GPU_BITMAP_ENTRIES || self.bitmap_bytes + bytes > MAX_GPU_BITMAP_BYTES {
            let oldest = self.bitmaps.iter().min_by_key(|(_, entry)| entry.used).map(|(id, _)| id.clone())?;
            self.remove_bitmap(&oldest);
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0, dpiY: 96.0,
        };
        let bitmap = unsafe { self.target.CreateBitmap(
            D2D_SIZE_U { width: icon.w, height: icon.h }, Some(icon.bgra.as_ptr().cast()), icon.w.checked_mul(4)?, &props,
        ) }.ok()?;
        self.bitmap_bytes += bytes;
        self.bitmaps.insert(id.to_string(), CachedBitmap { bitmap: bitmap.clone(), bytes, used: self.bitmap_epoch });
        Some(bitmap)
    }
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory: {e}"))?;
            Ok(Self { d2d, dwrite })
        }
    }

    pub fn create_surface(&self, w: i32, h: i32, scale: f32) -> Result<Surface, String> {
        unsafe {
            let owner=super::gdi::Resources::new(super::gdi::Win32,w,h)?;
            let mem_dc=owner.memory();

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target: ID2D1DCRenderTarget = self
                .d2d
                .CreateDCRenderTarget(&props)
                .map_err(|e| format!("CreateDCRenderTarget: {e}"))?;
            target
                .BindDC(mem_dc, &RECT { left: 0, top: 0, right: w, bottom: h })
                .map_err(|e| format!("BindDC: {e}"))?;

            let title_fmt = self.text_format(12.0, true, false, false)?;
            let fence_title_fmt = self.text_format(12.0, true, false, false)?;
            fence_title_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)
                .map_err(|e| e.to_string())?;
            let label_fmt = self.text_format(11.0, false, true, true)?;
            let tile_fmt = self.text_format(11.0, false, false, false)?;
            let (mem_dc,dib,old)=owner.into_parts();
            Ok(Surface {
                mem_dc,
                dib,
                old,
                target,
                title_fmt,
                fence_title_fmt,
                label_fmt,
                tile_fmt,
                bitmaps: HashMap::new(),
                bitmap_bytes: 0,
                bitmap_epoch: 0,
            })
        }
    }

    fn text_format(
        &self,
        size: f32,
        bold: bool,
        center: bool,
        wrap: bool,
    ) -> Result<IDWriteTextFormat, String> {
        unsafe {
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .map_err(|e| e.to_string())?;
            fmt.SetTextAlignment(if center {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            })
            .map_err(|e| e.to_string())?;
            fmt.SetParagraphAlignment(if center {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            })
            .map_err(|e| e.to_string())?;
            fmt.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })
                .map_err(|e| e.to_string())?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let sign = self.dwrite.CreateEllipsisTrimmingSign(&fmt).map_err(|e| e.to_string())?;
            fmt.SetTrimming(&trimming, &sign).map_err(|e| e.to_string())?;
            Ok(fmt)
        }
    }

    /// 全帧绘制并 ULW 提交。
    pub fn draw(&self, surface: &mut Surface, hwnd: HWND, view: &DrawView) -> Result<(), String> {
        let mut visible_icons = HashSet::new();
        for fence in &view.fences {
            if fence.collapsed || fence.overlay.is_some() { continue; }
            let mode = if fence.details { "details" } else if fence.tiles { "tiles" } else { "icons" };
            let m = metrics_for_mode(fence.rect.2, view.icon_size, mode);
            for (index, item) in fence.items.iter().enumerate() {
                let (_, y) = cell_origin_m(fence.rect, index, fence.scroll, &m);
                if y + m.ch >= fence.rect.1 + TITLEBAR_H && y <= fence.rect.1 + fence.rect.3 {
                    visible_icons.insert(item.id.to_string());
                }
            }
        }
        surface.retain_bitmaps(&visible_icons);
        unsafe {
            let t = surface.target.clone();
            let mut cursor = POINT::default();
            let cursor = GetCursorPos(&mut cursor).ok().map(|_| (
                (cursor.x - view.win_pos.0) as f32 / view.scale,
                (cursor.y - view.win_pos.1) as f32 / view.scale,
            ));
            let (bg, text, border, titlebar, hover, sel, sel_border) = palette(view.style);
            t.BeginDraw();
            t.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));

            // FIX-024：命中帷幕最先铺（栅栏内容绘制在其上），逻辑坐标全窗覆盖
            if view.hit_veil {
                let veil_b = t
                    .CreateSolidColorBrush(&rgba(0, 0, 0, 2.0 / 255.0), None)
                    .map_err(|e| e.to_string())?;
                let full = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: view.win_size.0 as f32 / view.scale,
                    bottom: view.win_size.1 as f32 / view.scale,
                };
                t.FillRectangle(&full, &veil_b);
            }

            let bg_b = t.CreateSolidColorBrush(&bg, None).map_err(|e| e.to_string())?;
            let border_b = t.CreateSolidColorBrush(&border, None).map_err(|e| e.to_string())?;
            let titlebar_b = t.CreateSolidColorBrush(&titlebar, None).map_err(|e| e.to_string())?;
            let text_b = t.CreateSolidColorBrush(&text, None).map_err(|e| e.to_string())?;
            let secondary_b = t.CreateSolidColorBrush(&D2D1_COLOR_F { a: text.a * 0.78, ..text }, None).map_err(|e| e.to_string())?;
            let error_b = t.CreateSolidColorBrush(&rgba(230, 89, 89, 1.0), None).map_err(|e| e.to_string())?;
            let hover_b = t.CreateSolidColorBrush(&hover, None).map_err(|e| e.to_string())?;
            let sel_b = t.CreateSolidColorBrush(&sel, None).map_err(|e| e.to_string())?;
            let sel_border_b = t.CreateSolidColorBrush(&sel_border, None).map_err(|e| e.to_string())?;
            let accent = if view.style.preset == "colorful" { (121, 78, 196) } else { (74, 125, 255) };
            let accent_b = t
                .CreateSolidColorBrush(&rgba(accent.0, accent.1, accent.2, 1.0), None)
                .map_err(|e| e.to_string())?;
            let white_b = t
                .CreateSolidColorBrush(&rgba(255, 255, 255, 1.0), None)
                .map_err(|e| e.to_string())?;
            let toastbg_b = t
                .CreateSolidColorBrush(
                    &if view.style.preset == "black" {
                        rgba(0, 0, 0, 1.0)
                    } else if view.style.preset == "colorful" {
                        rgba(247, 243, 255, 0.98)
                    } else if view.style.dark {
                        rgba(16, 16, 20, 0.92)
                    } else {
                        rgba(250, 250, 252, 0.95)
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;

            for fence in &view.fences {
                let m = metrics_for_mode(fence.rect.2, view.icon_size,
                    if fence.details { "details" } else if fence.tiles { "tiles" } else { "icons" });
                let (fx, fy, fw, fh) = fence.rect;
                let rect = D2D_RECT_F { left: fx, top: fy, right: fx + fw, bottom: fy + fh };
                let rr = D2D1_ROUNDED_RECT { rect, radiusX: RADIUS, radiusY: RADIUS };
                t.FillRoundedRectangle(&rr, &bg_b);
                let tb = D2D_RECT_F { left: fx, top: fy, right: fx + fw, bottom: fy + TITLEBAR_H };
                t.PushAxisAlignedClip(&tb, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                t.FillRoundedRectangle(&rr, &titlebar_b);
                t.PopAxisAlignedClip();
                if fence.highlight {
                    t.DrawRoundedRectangle(&rr, &sel_border_b, 2.0, None);
                } else {
                    t.DrawRoundedRectangle(&rr, &border_b, 1.0, None);
                }
                // 贴边收起：细条上的抓手指示条
                if let Some((gx, gy, gw, gh)) = fence.grip {
                    let grip = D2D_RECT_F { left: gx, top: gy, right: gx + gw, bottom: gy + gh };
                    let grip_rr = D2D1_ROUNDED_RECT { rect: grip, radiusX: 1.5, radiusY: 1.5 };
                    t.FillRoundedRectangle(&grip_rr, &accent_b);
                }

                // v1.2 传送门：标题前的文件夹徽标（自绘小文件夹形状）
                if fence.portal {
                    let gx = fx + 10.0;
                    let gy = fy + (TITLEBAR_H - 11.0) / 2.0;
                    let tab = D2D_RECT_F { left: gx, top: gy, right: gx + 6.0, bottom: gy + 4.0 };
                    let tab_rr = D2D1_ROUNDED_RECT { rect: tab, radiusX: 1.5, radiusY: 1.5 };
                    t.FillRoundedRectangle(&tab_rr, &text_b);
                    let body_r = D2D_RECT_F {
                        left: gx,
                        top: gy + 2.5,
                        right: gx + 13.0,
                        bottom: gy + 11.0,
                    };
                    let body_rr = D2D1_ROUNDED_RECT { rect: body_r, radiusX: 2.0, radiusY: 2.0 };
                    t.FillRoundedRectangle(&body_rr, &text_b);
                } else if fw >= 120.0 {
                    let icon = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: fx + 10.0, top: fy + 7.0, right: fx + 23.0, bottom: fy + 20.0 },
                        radiusX: 2.5, radiusY: 2.5,
                    };
                    t.DrawRoundedRectangle(&icon, &secondary_b, 1.2, None);
                    t.FillRectangle(&D2D_RECT_F { left: fx + 10.0, top: fy + 11.0, right: fx + 23.0, bottom: fy + 12.0 }, &secondary_b);
                }
                let title_w: Vec<u16> = fence.title.encode_utf16().collect();
                let title_layout = title_layout(fence.rect, fence.portal, fence.badge.is_some());
                let title_rect = d2d_rect(title_layout.title);
                t.DrawText(
                    &title_w,
                    &surface.fence_title_fmt,
                    &title_rect,
                    &text_b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let more_rect = d2d_rect(title_layout.more);
                for offset in [-4.0, 0.0, 4.0] {
                    let dot = D2D_RECT_F {
                        left: (more_rect.left + more_rect.right) / 2.0 + offset - 1.0,
                        top: fy + TITLEBAR_H / 2.0 - 1.0,
                        right: (more_rect.left + more_rect.right) / 2.0 + offset + 1.0,
                        bottom: fy + TITLEBAR_H / 2.0 + 1.0,
                    };
                    t.FillRectangle(&dot, &text_b);
                }
                let hovered = cursor.is_some_and(|(x, y)| x >= fx && x < fx + fw && y >= fy && y < fy + fh);
                if hovered || fence.items.iter().any(|item| item.focused) {
                    if let Some(collapse) = title_layout.collapse {
                        let glyph: Vec<u16> = if fence.collapsed { "⌄" } else { "⌃" }.encode_utf16().collect();
                        t.DrawText(&glyph, &surface.label_fmt, &d2d_rect(collapse), &text_b,
                            D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
                // v1.2 截断角标（"500+"）
                if let (Some(badge), Some(badge_rect)) = (fence.badge, title_layout.badge) {
                    let br = d2d_rect(badge_rect);
                    let brr = D2D1_ROUNDED_RECT { rect: br, radiusX: 8.0, radiusY: 8.0 };
                    t.FillRoundedRectangle(&brr, &hover_b);
                    let badge_w: Vec<u16> = badge.encode_utf16().collect();
                    let btext = D2D_RECT_F { left: br.left, top: fy, right: br.right, bottom: fy + TITLEBAR_H };
                    t.DrawText(
                        &badge_w,
                        &surface.tile_fmt,
                        &btext,
                        &text_b,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }

                if fence.collapsed {
                    continue;
                }
                // v1.2 传送门占位（文件夹不可用等）：内容区居中文案
                if let Some(overlay) = fence.overlay {
                    let or = D2D_RECT_F {
                        left: fx + 12.0,
                        top: fy + TITLEBAR_H + (fh - TITLEBAR_H) * 0.35,
                        right: fx + fw - 12.0,
                        bottom: fy + fh - 8.0,
                    };
                    let overlay_w: Vec<u16> = overlay.encode_utf16().collect();
                    t.DrawText(
                        &overlay_w,
                        &surface.label_fmt,
                        &or,
                        &text_b,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                    continue;
                }
                let body = D2D_RECT_F {
                    left: fx,
                    top: fy + TITLEBAR_H,
                    right: fx + fw,
                    bottom: fy + fh,
                };
                t.PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                for (idx, item) in fence.items.iter().enumerate() {
                    let (cx, cy) = cell_origin_m(fence.rect, idx, fence.scroll, &m);
                    if cy + m.ch < fy + TITLEBAR_H || cy > fy + fh {
                        continue;
                    }
                    let cell = D2D_RECT_F {
                        left: cx,
                        top: cy,
                        right: cx + m.cw,
                        bottom: cy + m.ch - 4.0,
                    };
                    let cell_rr = D2D1_ROUNDED_RECT { rect: cell, radiusX: 6.0, radiusY: 6.0 };
                    if item.selected {
                        t.FillRoundedRectangle(&cell_rr, &sel_b);
                        t.DrawRoundedRectangle(&cell_rr, &sel_border_b, 1.0, None);
                    } else if item.hovered {
                        t.FillRoundedRectangle(&cell_rr, &hover_b);
                    }
                    if item.focused {
                        let focus = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F { left: cell.left + 1.5, top: cell.top + 1.5, right: cell.right - 1.5, bottom: cell.bottom - 1.5 },
                            radiusX: 4.0, radiusY: 4.0,
                        };
                        t.DrawRoundedRectangle(&focus, &text_b, 1.5, None);
                    }
                    let e = item.anim;
                    let sz = m.icon * (0.4 + 0.6 * e);
                    let (ix, iy) = if m.tiles {
                        (cx + 8.0 + (m.icon - sz) / 2.0, cy + (m.ch - 4.0 - sz) / 2.0)
                    } else {
                        (cx + (m.cw - sz) / 2.0, cy + 4.0 + (m.icon - sz) / 2.0)
                    };
                    let dest = D2D_RECT_F { left: ix, top: iy, right: ix + sz, bottom: iy + sz };
                    if let Some(bmp) = item.icon.and_then(|icon| surface.bitmap(item.id, icon)) {
                        t.DrawBitmap(
                            &bmp,
                            Some(&dest),
                            e,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    } else {
                        // 兜底与最终图片占同一槽位，提取失败时也保留可辨认的文件形状。
                        let inset = sz * 0.15;
                        let placeholder = D2D_RECT_F { left: ix + inset, top: iy + inset, right: ix + sz - inset, bottom: iy + sz - inset };
                        let placeholder_rr = D2D1_ROUNDED_RECT { rect: placeholder, radiusX: 2.0, radiusY: 2.0 };
                        t.DrawRoundedRectangle(&placeholder_rr, &secondary_b, 1.5, None);
                        if item.kind == "folder" {
                            let tab = D2D_RECT_F { left: placeholder.left, top: placeholder.top - sz * 0.1, right: placeholder.left + sz * 0.3, bottom: placeholder.top + sz * 0.1 };
                            t.FillRectangle(&tab, &secondary_b);
                        } else {
                            for offset in [0.4, 0.6] {
                                let line = D2D_RECT_F { left: placeholder.left + sz * 0.12, top: iy + sz * offset, right: placeholder.right - sz * 0.12, bottom: iy + sz * offset + 1.0 };
                                t.FillRectangle(&line, &secondary_b);
                            }
                        }
                    }
                    if item.busy || item.error {
                        let status: Vec<u16> = if item.error { "!" } else { "…" }.encode_utf16().collect();
                        let status_rect = D2D_RECT_F { left: ix + sz - 8.0, top: iy - 5.0, right: ix + sz + 8.0, bottom: iy + 11.0 };
                        let status_rr = D2D1_ROUNDED_RECT { rect: status_rect, radiusX: 8.0, radiusY: 8.0 };
                        t.FillRoundedRectangle(&status_rr, &toastbg_b);
                        t.DrawText(&status, &surface.fence_title_fmt, &status_rect, if item.error { &error_b } else { &accent_b },
                            D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let name_w: Vec<u16> = item.name.encode_utf16().collect();
                    if m.tiles {
                        let (show_date, show_type, show_size) = if m.details { detail_columns(fw) } else { (false, false, false) };
                        let reserved = if show_date { 86.0 } else { 0.0 }
                            + if show_type { 62.0 } else { 0.0 } + if show_size { 62.0 } else { 0.0 };
                        let label = D2D_RECT_F {
                            left: cx + 8.0 + m.icon + 8.0,
                            top: cy,
                            right: cx + m.cw - 6.0 - reserved,
                            bottom: if m.details { cy + 25.0 } else { cy + m.ch - 4.0 },
                        };
                        t.DrawText(
                            &name_w,
                            &surface.tile_fmt,
                            &label,
                            &text_b,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                        if m.details {
                            let detail = if show_date {
                                if item.kind == "folder" { String::new() } else { item.ext.to_uppercase() }
                            } else { detail_text(item.kind, item.ext, item.size, item.modified) };
                            let detail_w: Vec<u16> = detail.encode_utf16().collect();
                            let detail_rect = D2D_RECT_F { left: label.left, top: cy + 23.0, right: label.right, bottom: cy + m.ch - 4.0 };
                            t.DrawText(&detail_w, &surface.tile_fmt, &detail_rect, &secondary_b,
                                D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                            let mut left = label.right + 8.0;
                            for (show, value, width) in [
                                (show_date, format_modified(item.modified), 86.0),
                                (show_type, item.ext.to_uppercase(), 62.0),
                                (show_size, if item.kind == "folder" { "—".into() } else { format_file_size(item.size) }, 62.0),
                            ] {
                                if !show { continue; }
                                let column = D2D_RECT_F { left, top: cy, right: left + width - 8.0, bottom: cy + m.ch - 4.0 };
                                t.DrawText(&value.encode_utf16().collect::<Vec<_>>(), &surface.tile_fmt, &column, &secondary_b,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                                left += width;
                            }
                        }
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
                    }
                }
                t.PopAxisAlignedClip();
            }

            // ---- 覆盖层：触边提示带 / 框选 / 拖拽幽灵 / Toast ----
            if let Some((hx, hy, hw, hh)) = view.edge_hint {
                let soft_b = t
                    .CreateSolidColorBrush(&rgba(accent.0, accent.1, accent.2, 0.40), None)
                    .map_err(|e| e.to_string())?;
                let hr = D2D_RECT_F { left: hx, top: hy, right: hx + hw, bottom: hy + hh };
                t.FillRectangle(&hr, &soft_b);
                t.DrawRectangle(&hr, &accent_b, 1.0, None);
            }
            if let Some((mx, my, mw, mh)) = view.marquee {
                let mr = D2D_RECT_F { left: mx, top: my, right: mx + mw, bottom: my + mh };
                t.FillRectangle(&mr, &hover_b);
                t.DrawRectangle(&mr, &sel_border_b, 1.0, None);
            }
            if let Some(ghost) = &view.ghost {
                let (gx, gy) = ghost.pos;
                if let Some(icon) = ghost.icon {
                    let bmp_key = "__ghost__".to_string();
                    surface.remove_bitmap(&bmp_key);
                    let props = D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    };
                    if let Ok(bmp) = t.CreateBitmap(
                        D2D_SIZE_U { width: icon.w, height: icon.h },
                        Some(icon.bgra.as_ptr() as *const _),
                        icon.w * 4,
                        &props,
                    ) {
                        let dest = D2D_RECT_F {
                            left: gx - view.icon_size / 2.0,
                            top: gy - view.icon_size / 2.0,
                            right: gx + view.icon_size / 2.0,
                            bottom: gy + view.icon_size / 2.0,
                        };
                        t.DrawBitmap(
                            &bmp,
                            Some(&dest),
                            0.85,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }
                }
                if ghost.count > 1 {
                    let badge = D2D_RECT_F {
                        left: gx + 10.0,
                        top: gy - view.icon_size / 2.0 - 8.0,
                        right: gx + 34.0,
                        bottom: gy - view.icon_size / 2.0 + 8.0,
                    };
                    let badge_rr = D2D1_ROUNDED_RECT { rect: badge, radiusX: 8.0, radiusY: 8.0 };
                    t.FillRoundedRectangle(&badge_rr, &accent_b);
                    let n: Vec<u16> = ghost.count.to_string().encode_utf16().collect();
                    t.DrawText(
                        &n,
                        &surface.label_fmt,
                        &badge,
                        &white_b,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                        DWRITE_MEASURING_MODE_NATURAL,
                    );
                }
            }
            if let Some(toast) = &view.toast {
                let (tx0, ty0, tw, th) = toast.rect;
                let trect = D2D_RECT_F { left: tx0, top: ty0, right: tx0 + tw, bottom: ty0 + th };
                let trr = D2D1_ROUNDED_RECT { rect: trect, radiusX: 8.0, radiusY: 8.0 };
                t.FillRoundedRectangle(&trr, &toastbg_b);
                t.DrawRoundedRectangle(&trr, &border_b, 1.0, None);
                let msg_w: Vec<u16> = toast.msg.encode_utf16().collect();
                let msg_rect = D2D_RECT_F {
                    left: tx0 + 14.0,
                    top: ty0,
                    right: tx0 + tw - 70.0,
                    bottom: ty0 + th,
                };
                t.DrawText(
                    &msg_w,
                    &surface.title_fmt,
                    &msg_rect,
                    &text_b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let undo_w: Vec<u16> = toast.undo.encode_utf16().collect();
                let (ux, uy, uw, uh) = toast.undo_rect;
                let undo_rect = D2D_RECT_F { left: ux, top: uy, right: ux + uw, bottom: uy + uh };
                t.DrawText(
                    &undo_w,
                    &surface.title_fmt,
                    &undo_rect,
                    &accent_b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            t.EndDraw(None, None).map_err(|e| format!("EndDraw: {e}"))?;

            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let pos = POINT { x: view.win_pos.0, y: view.win_pos.1 };
            let size = SIZE { cx: view.win_size.0, cy: view.win_size.1 };
            let src = POINT { x: 0, y: 0 };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pos),
                Some(&size),
                Some(surface.mem_dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow: {e}"))?;
            Ok(())
        }
    }

    /// 图标更新后失效对应位图缓存。
    #[allow(dead_code)]
    pub fn invalidate_bitmaps(surface: &mut Surface, ids: &[String]) {
        for id in ids {
            surface.remove_bitmap(id);
        }
    }
}

fn palette(
    style: &SceneStyle,
) -> (
    D2D1_COLOR_F,
    D2D1_COLOR_F,
    D2D1_COLOR_F,
    D2D1_COLOR_F,
    D2D1_COLOR_F,
    D2D1_COLOR_F,
    D2D1_COLOR_F,
) {
    // 毛玻璃模式：着色浓度由亚克力背板承担（随透明度滑杆），
    // 自绘层仅保留极低叠色保证文字对比；纯色模式仍由滑杆直接驱动
    let a = if style.solid { (style.opacity + 0.13).min(0.95) } else { 0.10 };
    if style.preset == "black" {
        (
            rgba(0, 0, 0, 1.0), rgba(255, 255, 255, 0.92),
            rgba(255, 255, 255, 0.18), rgba(255, 255, 255, 0.04),
            rgba(255, 255, 255, 0.10), rgba(255, 255, 255, 0.18), rgba(255, 255, 255, 0.45),
        )
    } else if style.preset == "colorful" {
        (
            rgba(247, 243, 255, a.max(0.45)), rgba(40, 29, 61, 0.92),
            rgba(121, 78, 196, 0.28), rgba(121, 78, 196, 0.12),
            rgba(121, 78, 196, 0.08), rgba(121, 78, 196, 0.16), rgba(121, 78, 196, 0.50),
        )
    } else if style.dark {
        (
            rgba(16, 16, 20, a),
            rgba(255, 255, 255, 0.85),
            rgba(255, 255, 255, 0.08),
            rgba(255, 255, 255, 0.03),
            rgba(255, 255, 255, 0.08),
            rgba(255, 255, 255, 0.14),
            rgba(255, 255, 255, 0.35),
        )
    } else {
        (
            rgba(250, 250, 252, a),
            rgba(0, 0, 0, 0.85),
            rgba(0, 0, 0, 0.08),
            rgba(255, 255, 255, 0.06),
            rgba(0, 0, 0, 0.06),
            rgba(0, 0, 0, 0.1),
            rgba(0, 0, 0, 0.3),
        )
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

fn d2d_rect(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: rect.0, top: rect.1, right: rect.0 + rect.2, bottom: rect.1 + rect.3 }
}

pub fn format_file_size(size: Option<u64>) -> String {
    let Some(size) = size else { return "—".into() };
    if size < 1024 { return format!("{size} B"); }
    let units = ["KB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = size as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() { value /= 1024.0; unit += 1; }
    format!("{value:.1} {}", units[unit])
}

/// 元数据日期按 UTC 日显示；无值与超出可表示年份的时间不伪造日期。
pub fn format_modified(modified: Option<u64>) -> String {
    let Some(seconds) = modified.filter(|seconds| *seconds <= 253_402_300_799) else { return "—".into() };
    let z = (seconds / 86_400) as i64 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 { year += 1; }
    format!("{year:04}-{month:02}-{day:02}")
}

fn detail_text(kind: &str, ext: &str, size: Option<u64>, modified: Option<u64>) -> String {
    let date = format_modified(modified);
    if kind == "folder" { return date; }
    let size = format_file_size(size);
    if ext.is_empty() { format!("{size} · {date}") }
    else { format!("{} · {size} · {date}", ext.to_uppercase()) }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn narrow_title_keeps_more_and_does_not_reserve_hidden_actions_or_badge() {
        let layout = title_layout((0.0, 0.0, 100.0, 120.0), true, true);
        assert_eq!(layout.title, (32.0, 0.0, 38.0, TITLEBAR_H));
        assert!(layout.collapse.is_none() && layout.badge.is_none());
        assert_eq!(title_action_at((0.0, 0.0, 100.0, 120.0), true, true, 85.0, 14.0), Some(TitleAction::More));
        assert_eq!(title_action_at((0.0, 0.0, 100.0, 120.0), true, true, 50.0, 14.0), None);
    }

    #[test]
    fn wide_title_actions_and_badge_never_overlap_caption() {
        let rect = (10.0, 20.0, 320.0, 240.0);
        let layout = title_layout(rect, true, true);
        let right = layout.title.0 + layout.title.2;
        assert!(right <= layout.badge.unwrap().0);
        assert_eq!(title_action_at(rect, true, true, 290.0, 34.0), Some(TitleAction::Collapse));
        assert_eq!(title_action_at(rect, true, true, 317.0, 34.0), Some(TitleAction::More));
    }

    #[test]
    fn fluent_titles_reserve_identity_and_actions_without_squeezing_both_sides() {
        for width in [16.0, 80.0, 100.0, 160.0, 230.0, 320.0, 640.0] {
            let layout = title_layout((10.0, 20.0, width, 200.0), false, true);
            assert!(layout.title.2 >= 0.0);
            if layout.title.2 > 0.0 {
                assert!(layout.title.0 + layout.title.2 <= layout.badge.unwrap_or(layout.collapse.unwrap_or(layout.more)).0);
            }
        }
        assert_eq!(title_layout((0.0, 0.0, 320.0, 200.0), false, false).title, (32.0, 0.0, 232.0, TITLEBAR_H));
        assert_eq!(detail_columns(419.0), (false, false, false));
        assert_eq!(detail_columns(420.0), (true, false, false));
        assert_eq!(detail_columns(520.0), (true, true, false));
        assert_eq!(detail_columns(620.0), (true, true, true));
    }

    #[test]
    fn details_geometry_is_single_column_and_preserves_grid_and_tiles() {
        let details = metrics_for_mode(480.0, 48.0, "details");
        assert_eq!((details.cols, details.cw, details.ch, details.icon), (1, 468.0, 48.0, 24.0));
        assert!(details.tiles && details.details);
        assert_eq!(content_height_m(10, &details), 492.0);
        assert_eq!(cell_origin_m((0.0, 0.0, 480.0, 300.0), 1, 0.0, &details), (6.0, 82.0));
        assert!(!metrics(480.0, 48.0, false).tiles);
        assert!(!metrics(480.0, 48.0, true).details);
    }

    #[test]
    fn unknown_metadata_is_not_presented_as_zero_or_epoch() {
        assert_eq!(format_file_size(None), "—");
        assert_eq!(format_file_size(Some(0)), "0 B");
        assert_eq!(format_file_size(Some(1536)), "1.5 KB");
        assert_eq!(format_modified(None), "—");
        assert_eq!(format_modified(Some(0)), "1970-01-01");
        assert_eq!(format_modified(Some(1_709_164_800)), "2024-02-29");
        assert_eq!(format_modified(Some(u64::MAX)), "—");
        assert_eq!(detail_text("file", "txt", None, None), "TXT · — · —");
        assert_eq!(detail_text("folder", "", Some(4096), None), "—");
    }

    #[test]
    fn gpu_cache_has_a_budget_and_releases_unseen_icons() {
        let renderer = Renderer::new().unwrap();
        let mut surface = renderer.create_surface(64, 64, 1.0).unwrap();
        let icon = IconRaw { w: 32, h: 32, bgra: vec![255; 32 * 32 * 4] };
        for index in 0..MAX_GPU_BITMAP_ENTRIES + 8 {
            assert!(surface.bitmap(&index.to_string(), &icon).is_some());
            assert!(surface.bitmaps.len() <= MAX_GPU_BITMAP_ENTRIES);
            assert!(surface.bitmap_bytes <= MAX_GPU_BITMAP_BYTES);
        }
        let keep = ["263".to_string()].into_iter().collect();
        surface.retain_bitmaps(&keep);
        assert_eq!(surface.bitmaps.len(), 1);
        assert_eq!(surface.bitmap_bytes, 32 * 32 * 4);
        surface.clear_bitmaps();
        assert_eq!(surface.bitmap_bytes, 0);
        assert!(surface.bitmap("bad", &IconRaw { w: 32, h: 32, bgra: vec![] }).is_none());
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn pure_black_surface_stays_black_and_opaque_at_low_opacity() {
        let style = SceneStyle { opacity: 0.2, solid: true, dark: true, preset: "black".into() };
        let (background, text, ..) = palette(&style);
        assert_eq!((background.r, background.g, background.b, background.a), (0.0, 0.0, 0.0, 1.0));
        assert!(text.r > 0.9 && text.g > 0.9 && text.b > 0.9);
    }

    #[test]
    fn colorful_fence_has_tinted_surface_and_distinct_selection() {
        let style = SceneStyle { opacity: 0.42, solid: false, dark: false, preset: "colorful".into() };
        let (background, text, _, _, hover, selected, _) = palette(&style);
        assert!(background.b > background.g && background.a >= 0.45);
        assert!(text.r < 0.2 && text.g < 0.2);
        assert!(selected.a > hover.a);
    }
}

#[cfg(test)]
mod desktop_passthrough_tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{GetObjectW, BITMAP};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_POPUP};

    struct TestWindow(HWND);
    impl Drop for TestWindow {
        fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.0); } }
    }

    fn alpha(surface: &Surface, x: usize, y: usize) -> u8 {
        unsafe {
            let mut bitmap = BITMAP::default();
            assert_ne!(GetObjectW(HGDIOBJ(surface.dib.0), std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bitmap as *mut BITMAP).cast())), 0);
            assert!(!bitmap.bmBits.is_null());
            *((bitmap.bmBits as *const u8).add(y * bitmap.bmWidthBytes as usize + x * 4 + 3))
        }
    }

    #[test]
    fn desktop_pixels_stay_transparent_and_external_drag_veil_is_fully_removed() {
        // 隐藏的自有 HWND：实际运行 D2D/ULW，不显示窗口或操作用户桌面。
        let window = TestWindow(unsafe { CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            w!("STATIC"), w!("sAura desktop transparency test"), WS_POPUP,
            0, 0, 256, 256, None, None, None, None).unwrap() });
        let renderer = Renderer::new().unwrap();
        let mut surface = renderer.create_surface(256, 256, 1.0).unwrap();
        let style = SceneStyle { opacity: 0.42, solid: true, dark: false, preset: "light".into() };
        let mut view = DrawView { win_pos: (0, 0), win_size: (256, 256), scale: 1.0,
            style: &style, icon_size: 48.0, fences: Vec::new(), marquee: None,
            ghost: None, toast: None, edge_hint: None, hit_veil: false };
        renderer.draw(&mut surface, window.0, &view).unwrap();
        assert_eq!(alpha(&surface, 20, 20), 0);
        view.fences.push(FenceDraw { rect: (100.0, 100.0, 140.0, 140.0), title: "Fence",
            collapsed: false, tiles: false, details: false, scroll: 0.0, items: Vec::new(), highlight: false,
            grip: None, portal: false, overlay: None, badge: None });
        renderer.draw(&mut surface, window.0, &view).unwrap();
        assert_eq!(alpha(&surface, 20, 20), 0);
        assert!(alpha(&surface, 160, 160) > 0);
        view.hit_veil = true;
        renderer.draw(&mut surface, window.0, &view).unwrap();
        assert!(alpha(&surface, 20, 20) > 0);
        view.hit_veil = false;
        renderer.draw(&mut surface, window.0, &view).unwrap();
        assert_eq!(alpha(&surface, 20, 20), 0);
        assert!(alpha(&surface, 160, 160) > 0);
    }
}
