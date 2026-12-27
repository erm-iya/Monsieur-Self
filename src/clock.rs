use anyhow::{Context, Result};
use image::{ImageFormat, Rgba, RgbaImage, imageops::FilterType};
use std::f32::consts::PI;
use std::io::Cursor;
use std::path::Path;

const CLOCK_SIZE: u32 = 768;

/// Render a crisp, anti-aliased analog clock PNG without Python/matplotlib.
/// If `background_path` points to a readable image, it is center-cropped and dimmed behind the dial.
pub fn render_clock_png(
    hour: u32,
    minute: u32,
    second: u32,
    background_path: Option<&Path>,
) -> Result<Vec<u8>> {
    let mut canvas = build_background(CLOCK_SIZE, background_path);
    let center = CLOCK_SIZE as f32 / 2.0;
    let radius = center * 0.86;

    // Outer metallic ring and subtle inner vignette.
    draw_ring(
        &mut canvas,
        center,
        center,
        radius,
        4.0,
        Rgba([120, 210, 255, 190]),
    );
    draw_ring(
        &mut canvas,
        center,
        center,
        radius - 12.0,
        1.5,
        Rgba([255, 255, 255, 45]),
    );

    // 60 minute ticks; every 5th tick is bolder for hour markers.
    for tick in 0..60 {
        let angle = (tick as f32) * (2.0 * PI / 60.0) - PI / 2.0;
        let is_hour = tick % 5 == 0;
        let outer = radius - 22.0;
        let inner = if is_hour { outer - 28.0 } else { outer - 12.0 };
        let width = if is_hour { 5.0 } else { 2.0 };
        let color = if is_hour {
            Rgba([240, 246, 255, 235])
        } else {
            Rgba([170, 190, 215, 140])
        };
        let (sin_a, cos_a) = angle.sin_cos();
        draw_segment(
            &mut canvas,
            center + cos_a * inner,
            center + sin_a * inner,
            center + cos_a * outer,
            center + sin_a * outer,
            width,
            color,
        );
    }

    let sec_f = second as f32;
    let min_f = minute as f32 + sec_f / 60.0;
    let hour_f = (hour % 12) as f32 + min_f / 60.0;

    let hour_angle = hour_f * (2.0 * PI / 12.0) - PI / 2.0;
    let min_angle = min_f * (2.0 * PI / 60.0) - PI / 2.0;
    let sec_angle = sec_f * (2.0 * PI / 60.0) - PI / 2.0;

    draw_hand_with_shadow(
        &mut canvas,
        center,
        hour_angle,
        -24.0,
        radius * 0.50,
        13.0,
        Rgba([235, 245, 255, 255]),
    );
    draw_hand_with_shadow(
        &mut canvas,
        center,
        min_angle,
        -30.0,
        radius * 0.72,
        8.5,
        Rgba([100, 210, 255, 255]),
    );
    draw_hand_with_shadow(
        &mut canvas,
        center,
        sec_angle,
        -42.0,
        radius * 0.80,
        3.5,
        Rgba([255, 92, 118, 255]),
    );

    // Center cap layering.
    draw_filled_circle(&mut canvas, center, center, 16.0, Rgba([20, 28, 42, 255]));
    draw_filled_circle(
        &mut canvas,
        center,
        center,
        10.0,
        Rgba([100, 210, 255, 255]),
    );
    draw_filled_circle(&mut canvas, center, center, 4.5, Rgba([255, 255, 255, 255]));

    let mut out = Vec::new();
    canvas
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .context("failed to encode clock PNG")?;
    Ok(out)
}

fn build_background(size: u32, background_path: Option<&Path>) -> RgbaImage {
    if let Some(path) = background_path.filter(|p| p.exists()) {
        if let Ok(img) = image::open(path) {
            let mut rgba = img
                .resize_to_fill(size, size, FilterType::Triangle)
                .to_rgba8();
            // Darken the photo slightly so the clock hands stay legible.
            for px in rgba.pixels_mut() {
                px[0] = (px[0] as f32 * 0.48) as u8;
                px[1] = (px[1] as f32 * 0.48) as u8;
                px[2] = (px[2] as f32 * 0.52) as u8;
                px[3] = 255;
            }
            return rgba;
        }
    }

    let c = size as f32 / 2.0;
    let max_d = c * 1.15;
    RgbaImage::from_fn(size, size, |x, y| {
        let dx = x as f32 - c;
        let dy = y as f32 - c;
        let t = ((dx * dx + dy * dy).sqrt() / max_d).clamp(0.0, 1.0);
        // Deep slate-navy radial gradient.
        let r = lerp(26.0, 9.0, t) as u8;
        let g = lerp(36.0, 13.0, t) as u8;
        let b = lerp(58.0, 24.0, t) as u8;
        Rgba([r, g, b, 255])
    })
}

fn draw_hand_with_shadow(
    img: &mut RgbaImage,
    center: f32,
    angle: f32,
    tail: f32,
    length: f32,
    width: f32,
    color: Rgba<u8>,
) {
    let (sin_a, cos_a) = angle.sin_cos();
    let x0 = center + cos_a * tail;
    let y0 = center + sin_a * tail;
    let x1 = center + cos_a * length;
    let y1 = center + sin_a * length;

    draw_segment(
        img,
        x0 + 3.0,
        y0 + 5.0,
        x1 + 3.0,
        y1 + 5.0,
        width + 2.0,
        Rgba([0, 0, 0, 90]),
    );
    draw_segment(img, x0, y0, x1, y1, width, color);
}

fn draw_segment(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    color: Rgba<u8>,
) {
    let half = width * 0.5;
    let pad = (half + 2.0).ceil() as i32;
    let min_x = (x0.min(x1) as i32 - pad).max(0);
    let max_x = (x0.max(x1) as i32 + pad).min(img.width() as i32 - 1);
    let min_y = (y0.min(y1) as i32 - pad).max(0);
    let max_y = (y0.max(y1) as i32 + pad).min(img.height() as i32 - 1);

    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let t = if len_sq > 1e-6 {
                (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let cov = (half + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), color, cov);
            }
        }
    }
}

fn draw_ring(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, thickness: f32, color: Rgba<u8>) {
    let half = thickness * 0.5;
    let outer = (radius + half + 2.0).ceil() as i32;
    let min_x = (cx as i32 - outer).max(0);
    let max_x = (cx as i32 + outer).min(img.width() as i32 - 1);
    let min_y = (cy as i32 - outer).max(0);
    let max_y = (cy as i32 + outer).min(img.height() as i32 - 1);

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let d = (((x as f32 + 0.5) - cx).powi(2) + ((y as f32 + 0.5) - cy).powi(2)).sqrt();
            let cov = (half + 0.75 - (d - radius).abs()).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), color, cov);
            }
        }
    }
}

fn draw_filled_circle(img: &mut RgbaImage, cx: f32, cy: f32, radius: f32, color: Rgba<u8>) {
    let outer = (radius + 2.0).ceil() as i32;
    let min_x = (cx as i32 - outer).max(0);
    let max_x = (cx as i32 + outer).min(img.width() as i32 - 1);
    let min_y = (cy as i32 - outer).max(0);
    let max_y = (cy as i32 + outer).min(img.height() as i32 - 1);

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let d = (((x as f32 + 0.5) - cx).powi(2) + ((y as f32 + 0.5) - cy).powi(2)).sqrt();
            let cov = (radius + 0.75 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), color, cov);
            }
        }
    }
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>, coverage: f32) {
    let sa = (src[3] as f32 / 255.0) * coverage;
    let inv = 1.0 - sa;
    dst[0] = (src[0] as f32 * sa + dst[0] as f32 * inv).round() as u8;
    dst[1] = (src[1] as f32 * sa + dst[1] as f32 * inv).round() as u8;
    dst[2] = (src[2] as f32 * sa + dst[2] as f32 * inv).round() as u8;
    dst[3] = 255;
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_clock_png_without_background() {
        let png = render_clock_png(10, 10, 30, None).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        assert!(png.len() > 2_000);
    }

    #[test]
    fn missing_background_falls_back_gracefully() {
        let png = render_clock_png(23, 59, 0, Some(Path::new("does-not-exist.png"))).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
    }
}
