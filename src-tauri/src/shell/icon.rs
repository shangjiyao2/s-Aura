//! 图标位图提取（架构 §3.4）：IShellItemImageFactory → PNG base64 data URL。

use base64::Engine;
use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};

/// 提取图标为 `data:image/png;base64,...`。`id` 为文件全路径或 `::{CLSID}`。
pub fn extract_png_base64(id: &str, size: u32) -> Result<String, String> {
    let (w, h, mut pixels) = super::image_proxy::extract_raw(id, size)?;
    // BGRA → RGBA（PNG 编码用）
    for px in pixels.chunks_exact_mut(4) {
        if px[3]>0 && px[3]<255 {for channel in 0..3 {px[channel]=((px[channel] as u32*255)/px[3] as u32).min(255) as u8;}}
        px.swap(0, 2);
    }
    let mut png = Vec::new();
    image::write_buffer_with_format(
        &mut std::io::Cursor::new(&mut png),
        &pixels,
        w,
        h,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("png encode: {e}"))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&png)
    ))
}

/// 原生渲染用（T7-1）：提取为预乘 alpha 的 BGRA 像素（D2D 位图直用）。
pub fn extract_raw_premultiplied(id: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    super::image_proxy::extract_raw(id,size)
}

/// 仅 helper 模式调用；其他入口必须经过隔离进程。
pub(super) fn extract_raw_direct(id: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, mut pixels) = extract_bgra(id, size)?;
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a < 255 {
            px[0] = (px[0] as u32 * a / 255) as u8;
            px[1] = (px[1] as u32 * a / 255) as u8;
            px[2] = (px[2] as u32 * a / 255) as u8;
        }
    }
    Ok((w, h, pixels))
}

/// 共用提取：直 alpha BGRA（全透明位图兜底为不透明）。
fn extract_bgra(id: &str, size: u32) -> Result<(u32, u32, Vec<u8>), String> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(id), None)
                .map_err(|e| format!("parse '{id}': {e}"))?;
        let hbmp = factory
            .GetImage(
                SIZE {
                    cx: size as i32,
                    cy: size as i32,
                },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .map_err(|e| format!("GetImage '{id}': {e}"))?;

        // 实际位图尺寸可能大于请求值（BIGGERSIZEOK）
        let mut bmp = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(hbmp.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bmp as *mut _ as *mut _),
        ) == 0
        {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return Err("GetObjectW failed".into());
        }
        let (w, h) = (bmp.bmWidth, bmp.bmHeight.abs());
        if w<=0||h<=0||w>1024||h>1024{let _=DeleteObject(HGDIOBJ(hbmp.0));return Err("Image dimensions exceed budget".into());}

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
        if lines == 0 {
            return Err("GetDIBits failed".into());
        }

        let mut has_alpha = false;
        for px in pixels.chunks_exact(4) {
            if px[3] != 0 {
                has_alpha = true;
                break;
            }
        }
        if !has_alpha {
            for px in pixels.chunks_exact_mut(4) {
                px[3] = 0xFF;
            }
        }
        Ok((w as u32, h as u32, pixels))
    }
}
