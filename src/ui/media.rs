use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::path::Path;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use egui::{ColorImage, Context, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{ExtendedColorType, GenericImageView, ImageEncoder};
use messaging_protocol::MAX_PROFILE_IMAGE_LEN;

use crate::models::ProfileImageTarget;

const MAX_UPLOAD_FILE_BYTES: u64 = 15 * 1024 * 1024;
const AVATAR_SIZE: u32 = 160;
const BANNER_WIDTH: u32 = 560;
const BANNER_HEIGHT: u32 = 224;
const MAX_CACHED_TEXTURES: usize = 64;

#[derive(Clone, Default)]
struct ProfileTextureCache {
    textures: HashMap<(u64, bool), TextureHandle>,
}

fn hash_data_uri(data_uri: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    data_uri.hash(&mut hasher);
    hasher.finish()
}

/// Center-crop and resize raw image bytes into a compact base64 `data:image/*` URI.
pub fn encode_profile_image_from_bytes(
    bytes: &[u8],
    target: ProfileImageTarget,
) -> Result<String, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("Could not decode image file: {e}"))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("Selected image has zero dimensions.".to_string());
    }

    let uri = match target {
        ProfileImageTarget::Avatar => {
            let side = w.min(h).max(1);
            let crop_x = (w - side) / 2;
            let crop_y = (h - side) / 2;
            let resized = img
                .crop_imm(crop_x, crop_y, side, side)
                .resize_exact(AVATAR_SIZE, AVATAR_SIZE, FilterType::Lanczos3);
            let rgba = resized.to_rgba8();
            let mut png_bytes = Vec::new();
            let encoder = PngEncoder::new(&mut png_bytes);
            encoder
                .write_image(
                    rgba.as_raw(),
                    AVATAR_SIZE,
                    AVATAR_SIZE,
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| format!("Failed to encode PNG avatar: {e}"))?;
            format!("data:image/png;base64,{}", BASE64_STANDARD.encode(&png_bytes))
        }
        ProfileImageTarget::Banner => {
            // Center-crop to 5:2 (560x224) aspect ratio before resizing.
            let target_ratio = BANNER_WIDTH as f32 / BANNER_HEIGHT as f32;
            let src_ratio = w as f32 / h as f32;
            let (crop_w, crop_h) = if src_ratio > target_ratio {
                let cw = ((h as f32) * target_ratio).round().max(1.0) as u32;
                (cw.min(w), h)
            } else {
                let ch = ((w as f32) / target_ratio).round().max(1.0) as u32;
                (w, ch.min(h))
            };
            let crop_x = (w - crop_w) / 2;
            let crop_y = (h - crop_h) / 2;
            let resized = img
                .crop_imm(crop_x, crop_y, crop_w, crop_h)
                .resize_exact(BANNER_WIDTH, BANNER_HEIGHT, FilterType::Lanczos3);
            let rgb = resized.to_rgb8();
            let mut jpg_bytes = Vec::new();
            let mut cursor = Cursor::new(&mut jpg_bytes);
            let encoder = JpegEncoder::new_with_quality(&mut cursor, 88);
            encoder
                .write_image(
                    rgb.as_raw(),
                    BANNER_WIDTH,
                    BANNER_HEIGHT,
                    ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("Failed to encode JPEG banner: {e}"))?;
            format!(
                "data:image/jpeg;base64,{}",
                BASE64_STANDARD.encode(&jpg_bytes)
            )
        }
    };

    if uri.len() > MAX_PROFILE_IMAGE_LEN {
        return Err(format!(
            "Encoded image exceeds maximum size of {} KB.",
            MAX_PROFILE_IMAGE_LEN / 1024
        ));
    }

    Ok(uri)
}

/// Read an image file from disk (capped at 15 MB) and encode it for avatar or banner use.
pub fn load_profile_image_from_path(
    path: &Path,
    target: ProfileImageTarget,
) -> Result<String, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed to read selected file metadata: {e}"))?;
    if meta.len() > MAX_UPLOAD_FILE_BYTES {
        return Err("Selected image exceeds the 15 MB file limit.".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Failed to read image file: {e}"))?;
    encode_profile_image_from_bytes(&bytes, target)
}

/// Decode a `data:image/*;base64,...` URI into an egui [`ColorImage`], optionally applying
/// a smooth anti-aliased circular alpha mask.
pub fn decode_data_uri_to_color_image(data_uri: &str, circular_mask: bool) -> Option<ColorImage> {
    let trimmed = data_uri.trim();
    if !trimmed.starts_with("data:image/") {
        return None;
    }
    let (_, b64) = trimmed.split_once(";base64,")?;
    let raw_bytes = BASE64_STANDARD.decode(b64.trim()).ok()?;
    let decoded = image::load_from_memory(&raw_bytes).ok()?;
    let mut rgba = decoded.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }

    if circular_mask {
        let wf = w as f32;
        let hf = h as f32;
        let cx = (wf - 1.0) * 0.5;
        let cy = (hf - 1.0) * 0.5;
        let radius = wf.min(hf) * 0.5;
        let feather = 1.5_f32;
        for (px, py, pixel) in rgba.enumerate_pixels_mut() {
            let dist = (px as f32 - cx).hypot(py as f32 - cy);
            if dist >= radius {
                pixel[3] = 0;
            } else if dist > radius - feather {
                let alpha_scale = ((radius - dist) / feather).clamp(0.0, 1.0);
                pixel[3] = ((pixel[3] as f32) * alpha_scale).round() as u8;
            }
        }
    }

    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

/// Retrieve (or decode and cache) a circularly masked avatar texture.
pub fn get_avatar_texture(ctx: &Context, data_uri: &str) -> Option<TextureHandle> {
    get_cached_texture(ctx, data_uri, true)
}

/// Retrieve (or decode and cache) an unmasked image texture (for banners and rounded-square rail icons).
pub fn get_raw_image_texture(ctx: &Context, data_uri: &str) -> Option<TextureHandle> {
    get_cached_texture(ctx, data_uri, false)
}

fn get_cached_texture(
    ctx: &Context,
    data_uri: &str,
    circular_mask: bool,
) -> Option<TextureHandle> {
    let key = (hash_data_uri(data_uri), circular_mask);
    let cache_id = egui::Id::new("profile_image_texture_cache");

    if let Some(existing) = ctx.data_mut(|d| {
        d.get_temp::<ProfileTextureCache>(cache_id)
            .and_then(|c| c.textures.get(&key).cloned())
    }) {
        return Some(existing);
    }

    let color_img = decode_data_uri_to_color_image(data_uri, circular_mask)?;
    let tex = ctx.load_texture(
        format!("profile_img_{}_{}", key.0, circular_mask),
        color_img,
        TextureOptions::LINEAR,
    );

    ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_default::<ProfileTextureCache>(cache_id);
        if cache.textures.len() >= MAX_CACHED_TEXTURES {
            cache.textures.clear();
        }
        cache.textures.insert(key, tex.clone());
    });

    Some(tex)
}

/// Compute UV coordinates that cover-fit `tex_size` into `rect_size` without distortion.
pub fn cover_uv(tex_size: Vec2, rect_size: Vec2) -> Rect {
    if tex_size.x <= 0.0 || tex_size.y <= 0.0 || rect_size.x <= 0.0 || rect_size.y <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    let tex_aspect = tex_size.x / tex_size.y;
    let rect_aspect = rect_size.x / rect_size.y;

    if tex_aspect > rect_aspect {
        let u_span = (rect_aspect / tex_aspect).clamp(0.0, 1.0);
        let u_min = (1.0 - u_span) * 0.5;
        Rect::from_min_max(Pos2::new(u_min, 0.0), Pos2::new(u_min + u_span, 1.0))
    } else {
        let v_span = (tex_aspect / rect_aspect).clamp(0.0, 1.0);
        let v_min = (1.0 - v_span) * 0.5;
        Rect::from_min_max(Pos2::new(0.0, v_min), Pos2::new(1.0, v_min + v_span))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn make_synthetic_png(w: u32, h: u32) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = Rgba([
                ((x * 3) % 255) as u8,
                ((y * 5) % 255) as u8,
                210,
                255,
            ]);
        }
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    }

    #[test]
    fn encode_avatar_produces_square_png_with_circular_alpha_mask() {
        let raw_png = make_synthetic_png(320, 200);
        let uri = encode_profile_image_from_bytes(&raw_png, ProfileImageTarget::Avatar)
            .expect("avatar encoding should succeed");
        assert!(uri.starts_with("data:image/png;base64,"));

        let decoded = decode_data_uri_to_color_image(&uri, true)
            .expect("avatar URI should decode with circular mask");
        assert_eq!(decoded.size, [160, 160]);

        // Corner pixels are masked transparent, center pixel is opaque.
        assert_eq!(decoded[(0, 0)].a(), 0);
        assert_eq!(decoded[(159, 0)].a(), 0);
        assert_eq!(decoded[(0, 159)].a(), 0);
        assert_eq!(decoded[(80, 80)].a(), 255);
    }

    #[test]
    fn encode_banner_produces_5_by_2_jpeg() {
        let raw_png = make_synthetic_png(800, 600);
        let uri = encode_profile_image_from_bytes(&raw_png, ProfileImageTarget::Banner)
            .expect("banner encoding should succeed");
        assert!(uri.starts_with("data:image/jpeg;base64,"));

        let decoded =
            decode_data_uri_to_color_image(&uri, false).expect("banner URI should decode");
        assert_eq!(decoded.size, [560, 224]);
    }

    #[test]
    fn invalid_image_bytes_return_error_without_panicking() {
        let err = encode_profile_image_from_bytes(b"not-an-image", ProfileImageTarget::Avatar)
            .unwrap_err();
        assert!(err.contains("Could not decode image"));
        assert!(decode_data_uri_to_color_image("not-a-uri", true).is_none());
    }
}
