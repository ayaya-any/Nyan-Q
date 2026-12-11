use gpui_kit::{AssetSource, ImageSource, RenderImage, Result, SharedString};
use image::{Frame, RgbaImage};
use nyanq_core::types::TrayStatus;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub const STARTER_YAML: &str = include_str!("../../../resources/config/starter.yaml");
/// High-resolution 512x512 master icon used for crisp DPI-matched Lanczos3 downsampling.
pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../resources/icons/app.png");

const TRAY_DEFAULT_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/default-128.png");
const TRAY_RULE_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/rule-128.png");
const TRAY_GLOBAL_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/global-128.png");
const TRAY_DIRECT_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/direct-128.png");
const TRAY_TUN_PNG: &[u8] = include_bytes!("../../../resources/icons/tray/tun-128.png");

pub fn tray_icon_png(status: TrayStatus) -> &'static [u8] {
    match status {
        TrayStatus::Default => TRAY_DEFAULT_PNG,
        TrayStatus::Rule => TRAY_RULE_PNG,
        TrayStatus::Global => TRAY_GLOBAL_PNG,
        TrayStatus::Direct => TRAY_DIRECT_PNG,
        TrayStatus::Tun => TRAY_TUN_PNG,
    }
}

fn master_app_icon_rgba() -> Option<&'static RgbaImage> {
    static DECODED: OnceLock<Option<RgbaImage>> = OnceLock::new();
    DECODED
        .get_or_init(|| {
            image::load_from_memory(APP_ICON_PNG)
                .ok()
                .map(|img| img.into_rgba8())
        })
        .as_ref()
}

/// Returns a cached, 1:1 physical-pixel `ImageSource` for the Nyan-Q app icon,
/// antialiased from the 512x512 master via linear premultiplied-alpha Lanczos3 filtering.
/// This avoids D3D11 single-mip (`MipLevels = 1`) bilinear aliasing when downscaling.
pub fn app_icon_source(logical_px: f32, scale_factor: f32) -> ImageSource {
    let target_px = (logical_px * scale_factor.max(1.0))
        .round()
        .clamp(16.0, 512.0) as u32;
    static CACHE: OnceLock<Mutex<HashMap<u32, Arc<RenderImage>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    if let Ok(guard) = cache.lock()
        && let Some(img) = guard.get(&target_px)
    {
        return ImageSource::Render(img.clone());
    }

    let Some(master) = master_app_icon_rgba() else {
        return ImageSource::from("app/app.png");
    };

    let mut rgba = resample_rgba_lanczos3(master, target_px, target_px);
    // GPUI RenderImage stores BGRA pixels (see gpui::platform::decode_static_image_from_decoder).
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let render_img = Arc::new(RenderImage::new(vec![Frame::new(rgba)]));

    if let Ok(mut guard) = cache.lock() {
        guard.insert(target_px, render_img.clone());
    }
    ImageSource::Render(render_img)
}

/// Decodes and resamples a tray icon into exact RGBA bytes at `target_px x target_px`
/// using linear premultiplied-alpha Lanczos3 antialiasing.
pub fn tray_icon_rgba(
    status: TrayStatus,
    target_px: u32,
) -> std::result::Result<(Vec<u8>, u32, u32), String> {
    let target = target_px.clamp(16, 128);
    let master = image::load_from_memory(tray_icon_png(status))
        .map_err(|e| format!("解码托盘图标失败：{e}"))?
        .into_rgba8();
    let resized = resample_rgba_lanczos3(&master, target, target);
    let (w, h) = resized.dimensions();
    Ok((resized.into_raw(), w, h))
}

#[inline]
fn srgb_to_linear(c: u8) -> f32 {
    let x = c as f32 / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(c: f32) -> u8 {
    let x = c.clamp(0.0, 1.0);
    let s = if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

#[inline]
fn sinc(x: f32) -> f32 {
    if x.abs() < 1e-6 {
        1.0
    } else {
        let px = std::f32::consts::PI * x;
        px.sin() / px
    }
}

#[inline]
fn lanczos3(x: f32) -> f32 {
    let ax = x.abs();
    if ax < 3.0 {
        sinc(ax) * sinc(ax / 3.0)
    } else {
        0.0
    }
}

/// High-quality separable band-limited Lanczos3 resampling in linear premultiplied-alpha space.
pub fn resample_rgba_lanczos3(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    let (src_w, src_h) = src.dimensions();
    if src_w == dst_w && src_h == dst_h {
        return src.clone();
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;

    // 1. Convert source sRGB RGBA8 into linear premultiplied f32 RGBA.
    let mut lin = vec![[0.0f32; 4]; sw * sh];
    let raw = src.as_raw();
    for (i, px_out) in lin.iter_mut().enumerate() {
        let base = i * 4;
        let a = raw[base + 3] as f32 / 255.0;
        px_out[0] = srgb_to_linear(raw[base]) * a;
        px_out[1] = srgb_to_linear(raw[base + 1]) * a;
        px_out[2] = srgb_to_linear(raw[base + 2]) * a;
        px_out[3] = a;
    }

    // 2. Horizontal pass (src_w -> dst_w)
    let scale_x = (src_w as f32 / dst_w as f32).max(1.0);
    let support_x = 3.0 * scale_x;
    let inv_scale_x = 1.0 / scale_x;
    let mut horiz = vec![[0.0f32; 4]; dw * sh];

    for dx in 0..dw {
        let center = (dx as f32 + 0.5) * (src_w as f32 / dst_w as f32) - 0.5;
        let left = (center - support_x).floor().max(0.0) as usize;
        let right = (center + support_x).ceil().min((sw - 1) as f32) as usize;

        let mut weights = Vec::with_capacity(right - left + 1);
        let mut wsum = 0.0f32;
        for sx in left..=right {
            let w = lanczos3((sx as f32 - center) * inv_scale_x);
            weights.push((sx, w));
            wsum += w;
        }
        let inv_wsum = if wsum.abs() > 1e-6 { 1.0 / wsum } else { 0.0 };

        for y in 0..sh {
            let row = y * sw;
            let mut acc = [0.0f32; 4];
            for &(sx, w) in &weights {
                let p = lin[row + sx];
                acc[0] += p[0] * w;
                acc[1] += p[1] * w;
                acc[2] += p[2] * w;
                acc[3] += p[3] * w;
            }
            horiz[y * dw + dx] = [
                acc[0] * inv_wsum,
                acc[1] * inv_wsum,
                acc[2] * inv_wsum,
                acc[3] * inv_wsum,
            ];
        }
    }

    // 3. Vertical pass (src_h -> dst_h) + unpremultiply + linear -> sRGB
    let scale_y = (src_h as f32 / dst_h as f32).max(1.0);
    let support_y = 3.0 * scale_y;
    let inv_scale_y = 1.0 / scale_y;
    let mut out = vec![0u8; dw * dh * 4];

    for dy in 0..dh {
        let center = (dy as f32 + 0.5) * (src_h as f32 / dst_h as f32) - 0.5;
        let top = (center - support_y).floor().max(0.0) as usize;
        let bottom = (center + support_y).ceil().min((sh - 1) as f32) as usize;

        let mut weights = Vec::with_capacity(bottom - top + 1);
        let mut wsum = 0.0f32;
        for sy in top..=bottom {
            let w = lanczos3((sy as f32 - center) * inv_scale_y);
            weights.push((sy, w));
            wsum += w;
        }
        let inv_wsum = if wsum.abs() > 1e-6 { 1.0 / wsum } else { 0.0 };

        for dx in 0..dw {
            let mut acc = [0.0f32; 4];
            for &(sy, w) in &weights {
                let p = horiz[sy * dw + dx];
                acc[0] += p[0] * w;
                acc[1] += p[1] * w;
                acc[2] += p[2] * w;
                acc[3] += p[3] * w;
            }
            let a = (acc[3] * inv_wsum).clamp(0.0, 1.0);
            let base = (dy * dw + dx) * 4;
            if a > 1e-5 {
                let inv_a = inv_wsum / a;
                out[base] = linear_to_srgb(acc[0] * inv_a);
                out[base + 1] = linear_to_srgb(acc[1] * inv_a);
                out[base + 2] = linear_to_srgb(acc[2] * inv_a);
                out[base + 3] = (a * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            } else {
                out[base] = 0;
                out[base + 1] = 0;
                out[base + 2] = 0;
                out[base + 3] = 0;
            }
        }
    }

    RgbaImage::from_raw(dst_w, dst_h, out).expect("resampled RGBA buffer matches dimensions")
}

/// Combined asset source: embedded Nyan-Q PNGs + the complete GPUI Kit Lucide icon catalog.
#[derive(Clone, Copy, Debug, Default)]
pub struct NyanAssets;

impl AssetSource for NyanAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "app/app.png" => Ok(Some(Cow::Borrowed(APP_ICON_PNG))),
            "app/tray-default.png" => Ok(Some(Cow::Borrowed(TRAY_DEFAULT_PNG))),
            "app/tray-rule.png" => Ok(Some(Cow::Borrowed(TRAY_RULE_PNG))),
            "app/tray-global.png" => Ok(Some(Cow::Borrowed(TRAY_GLOBAL_PNG))),
            "app/tray-direct.png" => Ok(Some(Cow::Borrowed(TRAY_DIRECT_PNG))),
            "app/tray-tun.png" => Ok(Some(Cow::Borrowed(TRAY_TUN_PNG))),
            _ => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanczos3_resampling_preserves_dimensions_and_alpha() {
        let master = master_app_icon_rgba().expect("512px master app icon decodes");
        assert_eq!(master.dimensions(), (512, 512));

        let icon34 = resample_rgba_lanczos3(master, 34, 34);
        assert_eq!(icon34.dimensions(), (34, 34));
        // Center pixel should remain opaque after linear premultiplied resampling
        assert!(icon34.get_pixel(17, 17)[3] > 200);

        let (tray20, w, h) = tray_icon_rgba(TrayStatus::Rule, 20).expect("tray icon 20px");
        assert_eq!((w, h), (20, 20));
        assert_eq!(tray20.len(), 20 * 20 * 4);
    }
}
