use std::path::Path;

use image::{imageops::FilterType, RgbaImage};

use crate::model::{FileFeatures, FileKind, FileNode};

pub const TILE_SIZE: u32 = 64;
pub const ATLAS_SIZE: u32 = 4096;
pub const TILES_PER_ROW: u32 = ATLAS_SIZE / TILE_SIZE;
pub const MAX_ATLAS_TILES: u32 = TILES_PER_ROW * TILES_PER_ROW;

pub fn kind_palette(kind: FileKind) -> ([u8; 3], [u8; 3]) {
    match kind {
        FileKind::Document => ([64, 132, 255], [22, 38, 78]),
        FileKind::Spreadsheet => ([52, 211, 153], [16, 56, 44]),
        FileKind::Presentation => ([251, 146, 60], [72, 34, 14]),
        FileKind::Pdf => ([248, 113, 113], [72, 22, 28]),
        FileKind::Code => ([167, 139, 250], [38, 28, 72]),
        FileKind::Text => ([148, 163, 184], [34, 42, 56]),
        FileKind::Image => ([244, 114, 182], [66, 24, 52]),
        FileKind::Audio => ([45, 212, 191], [14, 54, 54]),
        FileKind::Video => ([129, 140, 248], [28, 32, 76]),
        FileKind::Data => ([34, 211, 238], [12, 50, 62]),
        FileKind::Archive => ([245, 158, 11], [66, 42, 10]),
        FileKind::Ebook => ([217, 119, 6], [60, 34, 12]),
        FileKind::Other => ([148, 163, 184], [36, 40, 50]),
    }
}

/// Generate a 64x64 RGBA tile. Real image files are thumbnailed; other types
/// get a deterministic optical card with a type badge.
pub fn generate_tile(file: &FileNode, path: &Path, features: Option<&FileFeatures>) -> Vec<u8> {
    if file.kind == FileKind::Image && !matches!(file.extension.as_str(), "svg" | "ico" | "psd" | "ai" | "fig" | "heic") {
        if let Ok(img) = image::open(path) {
            let resized = img.resize_to_fill(TILE_SIZE, TILE_SIZE, FilterType::Triangle).to_rgba8();
            return resized.into_raw();
        }
    }
    let mut img = RgbaImage::new(TILE_SIZE, TILE_SIZE);
    draw_card(&mut img, file, features, TILE_SIZE);
    img.into_raw()
}

/// Generate a 512x512 RGBA micro thumbnail for the LRU pool / QuickLook.
pub fn generate_thumbnail(file: &FileNode, path: &Path, features: Option<&FileFeatures>, size: u32) -> Vec<u8> {
    if file.kind == FileKind::Image && !matches!(file.extension.as_str(), "svg" | "ico" | "psd" | "ai" | "fig" | "heic") {
        if let Ok(img) = image::open(path) {
            let resized = img.resize_to_fill(size, size, FilterType::CatmullRom).to_rgba8();
            return resized.into_raw();
        }
    }
    let mut img = RgbaImage::new(size, size);
    draw_card(&mut img, file, features, size);
    img.into_raw()
}

fn draw_card(img: &mut RgbaImage, file: &FileNode, features: Option<&FileFeatures>, size: u32) {
    let (accent, dark) = kind_palette(file.kind);
    let s = size as f32;
    // Background gradient.
    for y in 0..size {
        let t = y as f32 / s;
        let r = (dark[0] as f32 * (1.0 - t * 0.35) + 8.0 * t) as u8;
        let g = (dark[1] as f32 * (1.0 - t * 0.35) + 10.0 * t) as u8;
        let b = (dark[2] as f32 * (1.0 - t * 0.35) + 16.0 * t) as u8;
        for x in 0..size {
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    // Accent header bar.
    let bar_h = (s * 0.10).max(4.0) as u32;
    for y in 0..bar_h {
        for x in 0..size {
            let t = x as f32 / s;
            let r = (accent[0] as f32 * (0.75 + 0.25 * t)) as u8;
            let g = (accent[1] as f32 * (0.75 + 0.25 * t)) as u8;
            let b = (accent[2] as f32 * (0.75 + 0.25 * t)) as u8;
            img.put_pixel(x, y, image::Rgba([r, g, b, 255]));
        }
    }
    // Subtle inner glow.
    let glow_r = (s * 0.55) as i32;
    let cx = (s * 0.78) as i32;
    let cy = (s * 0.25) as i32;
    for y in 0..size as i32 {
        for x in 0..size as i32 {
            let d = (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            if d < glow_r as f32 {
                let a = (1.0 - d / glow_r as f32).powi(2) * 0.18;
                let p = img.get_pixel_mut(x as u32, y as u32);
                p[0] = (p[0] as f32 + accent[0] as f32 * a).min(255.0) as u8;
                p[1] = (p[1] as f32 + accent[1] as f32 * a).min(255.0) as u8;
                p[2] = (p[2] as f32 + accent[2] as f32 * a).min(255.0) as u8;
            }
        }
    }

    // Kind-specific decoration.
    match file.kind {
        FileKind::Spreadsheet | FileKind::Data => draw_grid(img, accent, size),
        FileKind::Code => draw_code_lines(img, accent, size, features),
        FileKind::Pdf | FileKind::Document | FileKind::Text | FileKind::Ebook => {
            draw_text_lines(img, accent, size, features)
        }
        FileKind::Image => draw_image_motif(img, accent, size),
        FileKind::Audio | FileKind::Video => draw_waveform(img, accent, size),
        _ => draw_text_lines(img, accent, size, features),
    }

    // Extension badge text.
    let label = if file.extension.is_empty() {
        "FILE".to_string()
    } else {
        file.extension.to_ascii_uppercase().chars().take(5).collect()
    };
    let scale = if size >= 256 { 4 } else { 1 };
    let text_w = label.chars().count() as u32 * 6 * scale;
    let text_h = 7 * scale;
    let tx = (size.saturating_sub(text_w)) / 2;
    let ty = (size * 72 / 100).saturating_sub(text_h / 2);
    draw_text(img, &label, tx as i32, ty as i32, scale, [245, 247, 250, 255]);
}

fn draw_grid(img: &mut RgbaImage, accent: [u8; 3], size: u32) {
    let pad = size / 8;
    let cell = (size - pad * 2) / 5;
    for row in 0..4u32 {
        for col in 0..5u32 {
            let x0 = pad + col * cell + 1;
            let y0 = pad + row * cell + 1;
            let x1 = (x0 + cell - 2).min(size - 1);
            let y1 = (y0 + cell - 2).min(size - 1);
            let alpha = if row == 0 { 0.55 } else { 0.22 };
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = img.get_pixel_mut(x, y);
                    p[0] = (p[0] as f32 * (1.0 - alpha) + accent[0] as f32 * alpha) as u8;
                    p[1] = (p[1] as f32 * (1.0 - alpha) + accent[1] as f32 * alpha) as u8;
                    p[2] = (p[2] as f32 * (1.0 - alpha) + accent[2] as f32 * alpha) as u8;
                }
            }
        }
    }
}

fn draw_code_lines(img: &mut RgbaImage, accent: [u8; 3], size: u32, features: Option<&FileFeatures>) {
    let lines = features
        .map(|f| f.text_excerpt.lines().take(6).map(|l| l.chars().count()).collect::<Vec<_>>())
        .unwrap_or_default();
    let pad = size / 8;
    let line_h = (size / 14).max(2);
    for i in 0..6u32 {
        let y = pad + i * line_h;
        if y + line_h / 2 >= size * 72 / 100 {
            break;
        }
        let frac = lines
            .get(i as usize)
            .map(|n| ((*n as f32) / 48.0).clamp(0.25, 0.9))
            .unwrap_or(0.35 + ((i * 37) % 50) as f32 / 100.0);
        let w = ((size - pad * 2) as f32 * frac) as u32;
        let c = if i % 3 == 0 { accent } else { [148, 163, 184] };
        for dy in 0..(line_h / 2).max(1) {
            for x in pad..(pad + w).min(size) {
                let p = img.get_pixel_mut(x, y + dy);
                p[0] = (p[0] as f32 * 0.35 + c[0] as f32 * 0.65) as u8;
                p[1] = (p[1] as f32 * 0.35 + c[1] as f32 * 0.65) as u8;
                p[2] = (p[2] as f32 * 0.35 + c[2] as f32 * 0.65) as u8;
            }
        }
    }
}

fn draw_text_lines(img: &mut RgbaImage, accent: [u8; 3], size: u32, features: Option<&FileFeatures>) {
    let pad = size / 8;
    let line_h = (size / 16).max(2);
    let lines = features
        .map(|f| f.text_excerpt.lines().take(5).map(|l| l.chars().count()).collect::<Vec<_>>())
        .unwrap_or_default();
    for i in 0..5u32 {
        let y = pad + i * line_h;
        if y + line_h / 2 >= size * 72 / 100 {
            break;
        }
        let frac = lines
            .get(i as usize)
            .map(|n| ((*n as f32) / 56.0).clamp(0.3, 0.92))
            .unwrap_or(0.45 + ((i * 29) % 45) as f32 / 100.0);
        let w = ((size - pad * 2) as f32 * frac) as u32;
        let c = if i == 0 { accent } else { [203, 213, 225] };
        for dy in 0..(line_h / 2).max(1) {
            for x in pad..(pad + w).min(size) {
                let p = img.get_pixel_mut(x, y + dy);
                p[0] = (p[0] as f32 * 0.35 + c[0] as f32 * 0.65) as u8;
                p[1] = (p[1] as f32 * 0.35 + c[1] as f32 * 0.65) as u8;
                p[2] = (p[2] as f32 * 0.35 + c[2] as f32 * 0.65) as u8;
            }
        }
    }
}

fn draw_image_motif(img: &mut RgbaImage, accent: [u8; 3], size: u32) {
    let pad = size / 8;
    let base_y = size * 62 / 100;
    for x in pad..(size - pad) {
        let t = (x - pad) as f32 / (size - pad * 2) as f32;
        let h = ((t * std::f32::consts::PI).sin() * (size as f32 * 0.22)) as u32;
        for y in (base_y.saturating_sub(h))..base_y {
            let p = img.get_pixel_mut(x, y);
            p[0] = (p[0] as f32 * 0.45 + accent[0] as f32 * 0.55) as u8;
            p[1] = (p[1] as f32 * 0.45 + accent[1] as f32 * 0.55) as u8;
            p[2] = (p[2] as f32 * 0.45 + accent[2] as f32 * 0.55) as u8;
        }
    }
    let r = (size / 10).max(2);
    let cx = size * 3 / 4;
    let cy = size / 4;
    for y in cy.saturating_sub(r)..(cy + r).min(size) {
        for x in cx.saturating_sub(r)..(cx + r).min(size) {
            if (x as i32 - cx as i32).pow(2) + (y as i32 - cy as i32).pow(2) <= (r * r) as i32 {
                img.put_pixel(x, y, image::Rgba([accent[0], accent[1], accent[2], 255]));
            }
        }
    }
}

fn draw_waveform(img: &mut RgbaImage, accent: [u8; 3], size: u32) {
    let pad = size / 8;
    let mid = size * 42 / 100;
    let bars = 18u32;
    let bar_w = ((size - pad * 2) / bars).max(1);
    for i in 0..bars {
        let h = (((i * 53 + 17) % 31) as f32 / 31.0 * 0.22 + 0.06) * size as f32;
        let x0 = pad + i * bar_w;
        let y0 = (mid as f32 - h) as u32;
        let y1 = (mid as f32 + h).min(size as f32 * 0.68) as u32;
        for y in y0..y1 {
            for x in x0..(x0 + bar_w.saturating_sub(1)).min(size) {
                let p = img.get_pixel_mut(x, y);
                p[0] = (p[0] as f32 * 0.35 + accent[0] as f32 * 0.65) as u8;
                p[1] = (p[1] as f32 * 0.35 + accent[1] as f32 * 0.65) as u8;
                p[2] = (p[2] as f32 * 0.35 + accent[2] as f32 * 0.65) as u8;
            }
        }
    }
}

fn draw_text(img: &mut RgbaImage, text: &str, x: i32, y: i32, scale: u32, color: [u8; 4]) {
    let mut cursor = x;
    for ch in text.chars() {
        let glyph = glyph_for(ch);
        for (row, line) in glyph.iter().enumerate() {
            for (col, c) in line.chars().enumerate() {
                if c == '#' {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = cursor + col as i32 * scale as i32 + dx as i32;
                            let py = y + row as i32 * scale as i32 + dy as i32;
                            if px >= 0 && py >= 0 && px < img.width() as i32 && py < img.height() as i32 {
                                img.put_pixel(px as u32, py as u32, image::Rgba(color));
                            }
                        }
                    }
                }
            }
        }
        cursor += 6 * scale as i32;
    }
}

fn glyph_for(ch: char) -> [&'static str; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [" ### ", "#   #", "#   #", "#####", "#   #", "#   #", "#   #"],
        'B' => ["#### ", "#   #", "#   #", "#### ", "#   #", "#   #", "#### "],
        'C' => [" ### ", "#   #", "#    ", "#    ", "#    ", "#   #", " ### "],
        'D' => ["#### ", "#   #", "#   #", "#   #", "#   #", "#   #", "#### "],
        'E' => ["#####", "#    ", "#    ", "#### ", "#    ", "#    ", "#####"],
        'F' => ["#####", "#    ", "#    ", "#### ", "#    ", "#    ", "#    "],
        'G' => [" ### ", "#   #", "#    ", "# ###", "#   #", "#   #", " ### "],
        'H' => ["#   #", "#   #", "#   #", "#####", "#   #", "#   #", "#   #"],
        'I' => ["#####", "  #  ", "  #  ", "  #  ", "  #  ", "  #  ", "#####"],
        'J' => ["  ###", "   # ", "   # ", "   # ", "   # ", "#  # ", " ##  "],
        'K' => ["#   #", "#  # ", "# #  ", "##   ", "# #  ", "#  # ", "#   #"],
        'L' => ["#    ", "#    ", "#    ", "#    ", "#    ", "#    ", "#####"],
        'M' => ["#   #", "## ##", "# # #", "# # #", "#   #", "#   #", "#   #"],
        'N' => ["#   #", "##  #", "# # #", "#  ##", "#   #", "#   #", "#   #"],
        'O' => [" ### ", "#   #", "#   #", "#   #", "#   #", "#   #", " ### "],
        'P' => ["#### ", "#   #", "#   #", "#### ", "#    ", "#    ", "#    "],
        'Q' => [" ### ", "#   #", "#   #", "#   #", "# # #", "#  # ", " ## #"],
        'R' => ["#### ", "#   #", "#   #", "#### ", "# #  ", "#  # ", "#   #"],
        'S' => [" ####", "#    ", "#    ", " ### ", "    #", "    #", "#### "],
        'T' => ["#####", "  #  ", "  #  ", "  #  ", "  #  ", "  #  ", "  #  "],
        'U' => ["#   #", "#   #", "#   #", "#   #", "#   #", "#   #", " ### "],
        'V' => ["#   #", "#   #", "#   #", "#   #", "#   #", " # # ", "  #  "],
        'W' => ["#   #", "#   #", "#   #", "# # #", "# # #", "## ##", "#   #"],
        'X' => ["#   #", "#   #", " # # ", "  #  ", " # # ", "#   #", "#   #"],
        'Y' => ["#   #", "#   #", " # # ", "  #  ", "  #  ", "  #  ", "  #  "],
        'Z' => ["#####", "    #", "   # ", "  #  ", " #   ", "#    ", "#####"],
        '0' => [" ### ", "#   #", "#  ##", "# # #", "##  #", "#   #", " ### "],
        '1' => ["  #  ", " ##  ", "  #  ", "  #  ", "  #  ", "  #  ", "#####"],
        '2' => [" ### ", "#   #", "    #", "   # ", "  #  ", " #   ", "#####"],
        '3' => ["#### ", "    #", "    #", " ### ", "    #", "    #", "#### "],
        '4' => ["   # ", "  ## ", " # # ", "#  # ", "#####", "   # ", "   # "],
        '5' => ["#####", "#    ", "#### ", "    #", "    #", "#   #", " ### "],
        '6' => [" ### ", "#    ", "#    ", "#### ", "#   #", "#   #", " ### "],
        '7' => ["#####", "    #", "   # ", "  #  ", " #   ", " #   ", " #   "],
        '8' => [" ### ", "#   #", "#   #", " ### ", "#   #", "#   #", " ### "],
        '9' => [" ### ", "#   #", "#   #", " ####", "    #", "    #", " ### "],
        '.' => ["     ", "     ", "     ", "     ", "     ", " ##  ", " ##  "],
        '-' => ["     ", "     ", "     ", "#####", "     ", "     ", "     "],
        '_' => ["     ", "     ", "     ", "     ", "     ", "     ", "#####"],
        _ => ["     ", "     ", "     ", "     ", "     ", "     ", "     "],
    }
}

pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let img = RgbaImage::from_raw(width, height, rgba.to_vec()).ok_or_else(|| "invalid rgba buffer".to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

pub fn tile_uv_rect(tile_index: u32) -> [f32; 4] {
    let idx = tile_index % MAX_ATLAS_TILES;
    let col = idx % TILES_PER_ROW;
    let row = idx / TILES_PER_ROW;
    let s = 1.0 / TILES_PER_ROW as f32;
    [col as f32 * s, row as f32 * s, (col + 1) as f32 * s, (row + 1) as f32 * s]
}

pub fn placeholder_tile_rgba() -> Vec<u8> {
    let mut img = RgbaImage::new(TILE_SIZE, TILE_SIZE);
    for y in 0..TILE_SIZE {
        for x in 0..TILE_SIZE {
            let v = 26 + ((x + y) % 16) as u8;
            img.put_pixel(x, y, image::Rgba([v, v + 4, v + 10, 255]));
        }
    }
    img.into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lineage::make_test_node;

    #[test]
    fn tile_is_64x64_rgba() {
        let node = make_test_node(1, "report_v2.docx", 1000, vec![1]);
        let tile = generate_tile(&node, Path::new("C:/nonexistent/report_v2.docx"), None);
        assert_eq!(tile.len(), 64 * 64 * 4);
        let png = encode_png(&tile, 64, 64).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn uv_rects_tile_the_atlas() {
        let r0 = tile_uv_rect(0);
        assert_eq!(r0, [0.0, 0.0, 1.0 / 64.0, 1.0 / 64.0]);
        let r63 = tile_uv_rect(63);
        assert!((r63[2] - 1.0).abs() < 1e-6);
        let r64 = tile_uv_rect(64);
        assert!((r64[1] - 1.0 / 64.0).abs() < 1e-6);
    }
}
