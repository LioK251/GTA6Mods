use std::path::Path;

use image::{Rgba, RgbaImage};

use crate::logo;

pub const SPOTIFY_LOGO_KEY: u64 = 0x5350_4F54_4946_5901;
pub const YTMUSIC_LOGO_KEY: u64 = 0x5954_4D55_5349_4302;

/// Generates Spotify and YouTube Music 256x256 wheel logos (.ttpf pools) if missing.
pub fn ensure_logos(folder: &Path) {
    if !logo::has_pool(folder, SPOTIFY_LOGO_KEY) {
        let img = render_spotify_logo();
        logo::write_rgba_pool(folder, SPOTIFY_LOGO_KEY, &img);
    }
    if !logo::has_pool(folder, YTMUSIC_LOGO_KEY) {
        let img = render_ytmusic_logo();
        logo::write_rgba_pool(folder, YTMUSIC_LOGO_KEY, &img);
    }
}

fn render_spotify_logo() -> RgbaImage {
    let size = logo::SIZE;
    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.5;
    let r_outer = size as f32 * 0.44;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5 - cx;
            let fy = y as f32 + 0.5 - cy;
            let dist = (fx * fx + fy * fy).sqrt();
            if dist > r_outer + 1.5 {
                continue;
            }
            let alpha = ((r_outer + 1.0 - dist).clamp(0.0, 1.0) * 255.0) as u8;
            // Spotify brand green (#1DB954)
            let mut color = Rgba([29, 185, 84, alpha]);

            // Three iconic curved arcs (dark charcoal #121212)
            let rx = fx * 0.985 + fy * 0.17;
            let ry = -fx * 0.17 + fy * 0.985;
            for &(arc_cy, arc_r, half_span, thick) in &[
                (152.0f32, 186.0f32, 64.0f32, 9.5f32),
                (176.0f32, 180.0f32, 54.0f32, 8.2f32),
                (198.0f32, 174.0f32, 43.0f32, 7.0f32),
            ] {
                let d_arc = ((rx * rx + (ry - arc_cy) * (ry - arc_cy)).sqrt() - arc_r).abs();
                if rx.abs() <= half_span && d_arc <= thick {
                    color = Rgba([18, 18, 18, alpha]);
                }
            }
            img.put_pixel(x, y, color);
        }
    }
    img
}

fn render_ytmusic_logo() -> RgbaImage {
    let size = logo::SIZE;
    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.5;
    let r_outer = size as f32 * 0.44;
    let r_ring_out = size as f32 * 0.30;
    let r_ring_in = size as f32 * 0.25;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5 - cx;
            let fy = y as f32 + 0.5 - cy;
            let dist = (fx * fx + fy * fy).sqrt();
            if dist > r_outer + 1.5 {
                continue;
            }
            let alpha = ((r_outer + 1.0 - dist).clamp(0.0, 1.0) * 255.0) as u8;
            // YouTube Music red (#FF0033)
            let mut color = Rgba([255, 0, 51, alpha]);

            // White inner ring
            if dist >= r_ring_in && dist <= r_ring_out {
                color = Rgba([255, 255, 255, alpha]);
            }

            // White play triangle centered slightly right
            let px = fx + 8.0;
            let py = fy;
            if (-16.0..=34.0).contains(&px) {
                let t = (px + 16.0) / 50.0;
                let max_y = (1.0 - t) * 28.0;
                if py.abs() <= max_y {
                    color = Rgba([255, 255, 255, alpha]);
                }
            }
            img.put_pixel(x, y, color);
        }
    }
    img
}
