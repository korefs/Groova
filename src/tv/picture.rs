//! A 16:9 canvas with room around the edges for TV overscan. The cover's
//! colours drift behind the fixed artwork and independently scrolling lyrics.

use std::sync::Arc;

use ab_glyph::{Font, FontRef, ScaleFont, point};
use image::{Rgb, RgbImage, imageops::{FilterType, resize}};

use super::{HEIGHT, Song, WIDTH};

const SIDE: u32 = 404;
const X: u32 = 782;
const Y: u32 = 94;
const LEFT: i32 = 86;
const GROOVA_GREEN: [u8; 3] = [189, 251, 97];
const MARGIN: usize = 160;
const BG_STEP_MS: u64 = 200;

pub(super) struct Picture {
    font: FontRef<'static>,
    logo: Option<image::RgbaImage>,
    song: Option<Arc<Song>>,
    backdrop: RgbImage,
    cover: RgbImage,
    base: RgbImage,
    canvas: RgbImage,
    bg_step: Option<u64>,
    rows: Vec<Row>,
    last: Option<(usize, u64, u64)>,
}

struct Row {
    start: i32,
    lines: Vec<String>,
    center: i32,
}

impl Picture {
    pub fn new() -> Self {
        Self {
            font: FontRef::try_from_slice(include_bytes!("../../assets/fonts/DMSans-Bold.ttf")).expect("bundled font"),
            logo: crate::appicon::get(crate::appicon::CLASSIC).rgba(44),
            song: None, backdrop: RgbImage::default(), cover: RgbImage::default(), bg_step: None,
            base: RgbImage::new(WIDTH as u32, HEIGHT as u32), canvas: RgbImage::default(), rows: Vec::new(), last: None,
        }
    }

    fn prepare(&mut self, song: &Song) {
        let cover = cover(song);
        let mut bg = resize(&cover, 4, 4, FilterType::Triangle);
        for p in bg.pixels_mut() {
            for (c, base) in p.0.iter_mut().zip([10, 10, 16]) {
                *c = base + *c / 4;
            }
        }
        self.cover = cover;
        let moving = song.bg_speed > 0.0 && song.cover.is_some() && bg.pixels().any(|p| p != bg.get_pixel(0, 0));
        if moving {
            self.backdrop = resize(&bg, (WIDTH + 2 * MARGIN) as u32, (HEIGHT + 2 * MARGIN) as u32, FilterType::Triangle);
        } else {
            self.backdrop = RgbImage::default();
            self.base = resize(&bg, WIDTH as u32, HEIGHT as u32, FilterType::Triangle);
        }
        self.bg_step = None;
        self.last = None;
        self.rows.clear();
        let mut y = 0;
        for (start, line) in &song.lines {
            let lines = wrap(&self.font, line, 49.0, 615.0, 4);
            let height = lines.len() as i32 * 50;
            self.rows.push(Row { start: *start, lines, center: y + height / 2 });
            y += height + 29;
        }
    }

    fn paint_base(&mut self, step: u64) {
        let song = self.song.as_deref();
        let base = &mut self.base;
        let pixels: &mut [u8] = base;
        // Warp a pre-blurred, oversized background a row at a time. Two slow
        // waves move different parts of the cover without per-pixel sampling.
        if self.backdrop.width() != 0 {
            let t = step as f32 * BG_STEP_MS as f32 * 0.001 * song.map_or(0.0, |s| s.bg_speed);
            let stride = self.backdrop.width() as usize;
            for (row, dst) in pixels.as_chunks_mut::<{ WIDTH * 3 }>().0.iter_mut().enumerate() {
                let v = row as f32 / HEIGHT as f32;
                let dx = 0.68 * (t * 0.29 + v * 3.8).sin() + 0.29 * (t * 0.43 - v * 5.2).sin();
                let dy = 0.64 * (t * 0.23 + v * 2.6).cos() + 0.32 * (t * 0.37 - v * 3.1).sin();
                let x = ((1.0 + dx) * MARGIN as f32).round() as usize;
                let y = row + ((1.0 + dy) * MARGIN as f32).round() as usize;
                let start = (y * stride + x) * 3;
                dst.copy_from_slice(&self.backdrop.as_raw()[start..start + WIDTH * 3]);
            }
        }
        let font = &self.font;
        for y in 0..SIDE {
            let dy = y.abs_diff(y.clamp(20, SIDE - 21));
            let inset = 20 - (400 - dy * dy).isqrt();
            let src = ((y * SIDE + inset) * 3) as usize;
            let dst = ((Y + y) as usize * WIDTH + (X + inset) as usize) * 3;
            let len = (SIDE - 2 * inset) as usize * 3;
            pixels[dst..dst + len].copy_from_slice(&self.cover.as_raw()[src..src + len]);
        }
        if let Some(logo) = &self.logo {
            for (x, y, pixel) in logo.enumerate_pixels() {
                let [r, g, b, a] = pixel.0;
                blend(base.get_pixel_mut(LEFT as u32 + x, 58 + y), [r, g, b], f32::from(a) / 255.0);
            }
        }
        text(base, font, crate::APP_NAME, 32.0, (142, 89), 0.96);
        let Some(song) = song else { return };
        if !self.rows.is_empty() {
            let title = wrap(font, &song.title, 36.0, SIDE as f32, 2);
            for (i, line) in title.iter().enumerate() {
                text(base, font, line, 36.0, (X as i32, 552 + 38 * i as i32), 1.0);
            }
            if let Some(artist) = wrap(font, &song.artist, 27.0, SIDE as f32, 1).first() {
                text(base, font, artist, 27.0, (X as i32, 551 + 38 * title.len() as i32), 0.67);
            }
        } else {
            let title = wrap(font, &song.title, 65.0, 610.0, 4);
            let top = 369 - title.len() as i32 * 33;
            for (i, line) in title.iter().enumerate() {
                text(base, font, line, 65.0, (LEFT, top + i as i32 * 66), 1.0);
            }
            if let Some(line) = wrap(font, &song.artist, 39.0, 610.0, 1).first() {
                text(base, font, line, 39.0, (LEFT, top + title.len() as i32 * 66), 0.65);
            }
        }
    }

    pub fn moving(&self) -> bool {
        self.backdrop.width() != 0
    }

    pub fn update(&mut self, song: Option<Arc<Song>>, ms: u64, freeze_bg: bool) -> Option<&[u8]> {
        let same = match (&self.song, &song) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if !same || self.bg_step.is_none() {
            self.prepare(song.as_deref().unwrap_or(&Song::default()));
            self.song = song;
        }
        // Freeze the backdrop under load, leaving the budget for the lyrics.
        let step = if self.moving() && !freeze_bg { ms / BG_STEP_MS } else { self.bg_step.unwrap_or(0) };
        if self.bg_step != Some(step) {
            self.paint_base(step);
            self.bg_step = Some(step);
            self.last = None;
        }
        let pos = (ms as i64 - self.song.as_ref().map_or(0, |s| s.offset) as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        let sung = self.rows.partition_point(|r| r.start <= pos);
        let active = sung.saturating_sub(1);
        // Finish a short line's scroll before the next one starts. Cache the
        // resting picture, but don't quantize the motion to 100 ms steps.
        let duration = self.rows.get(sung).filter(|_| sung > 0)
            .map_or(400, |next| next.start.saturating_sub(self.rows[active].start).clamp(1, 400));
        let elapsed = self.rows.get(active).map_or(0, |r| pos.saturating_sub(r.start).clamp(0, duration));
        let state = (sung, elapsed as u64, ms / 1000);
        if self.last == Some(state) { return None }
        self.last = Some(state);
        self.canvas.clone_from(&self.base);
        if let Some(row) = self.rows.get(active) {
            let prev = self.rows[active.saturating_sub(1)].center;
            let t = elapsed as f32 / duration as f32;
            let center = prev + ((row.center - prev) as f32 * t * t * (3.0 - 2.0 * t)).round() as i32;
            let highlight = (elapsed as f32 / duration.min(150) as f32).min(1.0);
            for (i, r) in self.rows.iter().enumerate().skip(active.saturating_sub(4)).take(10) {
                let top = 372 + r.center - center - r.lines.len() as i32 * 25;
                let emphasis = if i + 1 == sung { highlight } else if i + 2 == sung { 1.0 - highlight } else { 0.0 };
                let opacity = 0.43 + 0.57 * emphasis;
                let color = GROOVA_GREEN.map(|c| (255.0 - f32::from(255 - c) * emphasis).round() as u8);
                for (j, line) in r.lines.iter().enumerate() {
                    let y = top + j as i32 * 50 + 14;
                    if !(153..610).contains(&y) { continue }
                    let fade = ((y - 153).min(610 - y) as f32 / 100.0).min(1.0);
                    colored_text(&mut self.canvas, &self.font, line, 49.0, (LEFT, y), fade * opacity, color);
                }
            }
        }
        if let Some(total) = self.song.as_ref().map(|s| s.duration as u64).filter(|&n| n > 0) {
            let now = (ms / 1000).min(total);
            let time = |s: u64| format!("{}:{:02}", s / 60, s % 60);
            text(&mut self.canvas, &self.font, &time(now), 22.0, (LEFT, 658), 0.8);
            text(&mut self.canvas, &self.font, &time(total), 22.0, (1126, 658), 0.65);
            for x in 0..956 {
                let alpha = if x < (956 * now / total) as u32 { 0.95 } else { 0.2 };
                for y in 649..653 {
                    blend(self.canvas.get_pixel_mut(154 + x, y), [255; 3], alpha);
                }
            }
        }
        Some(&self.canvas)
    }
}

fn cover(song: &Song) -> RgbImage {
    if let Some(c) = &song.cover {
        let [w, h] = c.size;
        if w > 0 && h > 0 {
            let (w, h) = (w as u32, h as u32);
            let side = w.min(h);
            let (x, y, side) = crate::model::square_crop_px(w, h).unwrap_or(((w - side) / 2, (h - side) / 2, side));
            let square = RgbImage::from_fn(side, side, |i, j| {
                let p = c.pixels[(j + y) as usize * w as usize + (i + x) as usize];
                Rgb([p.r(), p.g(), p.b()])
            });
            return resize(&square, SIDE, SIDE, FilterType::Triangle);
        }
    }
    let fallback = image::load_from_memory(include_bytes!("../../assets/themes/covers/groova.jpg")).expect("bundled cover");
    fallback.resize_to_fill(SIDE, SIDE, FilterType::Triangle).into_rgb8()
}

fn blend(p: &mut Rgb<u8>, color: [u8; 3], alpha: f32) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha == 1.0 {
        p.0 = color;
        return;
    }
    let channel = |dst: u8, src: u8| (dst as f32 + (src as f32 - dst as f32) * alpha) as u8;
    p.0 = [channel(p[0], color[0]), channel(p[1], color[1]), channel(p[2], color[2])];
}

fn text(canvas: &mut RgbImage, font: &FontRef<'_>, s: &str, size: f32, pos: (i32, i32), opacity: f32) {
    colored_text(canvas, font, s, size, pos, opacity, [255; 3]);
}

fn colored_text(canvas: &mut RgbImage, font: &FontRef<'_>, s: &str, size: f32, (x, y): (i32, i32), opacity: f32, color: [u8; 3]) {
    let f = font.as_scaled(size);
    let mut at = x as f32;
    for c in crate::bidi::visual(s).chars() {
        let id = f.glyph_id(c);
        if let Some(glyph) = font.outline_glyph(id.with_scale_and_position(size, point(at, y as f32))) {
            let min = glyph.px_bounds().min;
            glyph.draw(|i, j, coverage| {
                if coverage > 0.0 && let Some(p) = canvas.get_pixel_mut_checked((min.x as i32 + i as i32) as u32, (min.y as i32 + j as i32) as u32) {
                    // Overlapping contours can cover a pixel more than once.
                    // Cap coverage before fading or the joins flash white.
                    blend(p, color, opacity * coverage.min(1.0));
                }
            });
        }
        at += f.h_advance(id);
    }
}

fn wrap(font: &FontRef<'_>, s: &str, size: f32, width: f32, limit: usize) -> Vec<String> {
    let f = font.as_scaled(size);
    let measure = |s: &str| s.chars().map(|c| f.h_advance(f.glyph_id(c))).sum::<f32>();
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in s.split_whitespace() {
        if !row.is_empty() {
            if measure(&row) + measure(" ") + measure(word) > width {
                rows.push(std::mem::take(&mut row));
            } else {
                row.push(' ');
            }
        }
        for c in word.chars() {
            if measure(&row) + f.h_advance(f.glyph_id(c)) > width {
                rows.push(std::mem::take(&mut row));
            }
            if rows.len() == limit {
                let last = &mut rows[limit - 1];
                while measure(last) + measure("…") > width { last.pop(); }
                last.push('…');
                return rows;
            }
            row.push(c);
        }
    }
    if !row.is_empty() { rows.push(row); }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_drifts_without_moving_the_sleeve_and_freezes_under_load() {
        let cover = egui::ColorImage::from_rgb([2, 2], &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let mut song = Arc::new(Song { cover: Some(Arc::new(cover)), bg_speed: 1.0, ..Default::default() });
        let mut picture = Picture::new();
        picture.update(Some(song.clone()), 0, false);
        let start = picture.canvas.clone();
        assert!(picture.update(Some(song.clone()), 90, false).is_none());
        assert!(picture.update(Some(song.clone()), 875, false).is_some());
        assert_ne!(picture.canvas, start);
        assert_eq!(picture.canvas.get_pixel(X + 80, Y + 80), start.get_pixel(X + 80, Y + 80));
        assert!(picture.update(Some(song.clone()), 500, true).is_none());
        picture.update(Some(song.clone()), 0, false);
        assert_eq!(picture.canvas, start);
        picture.update(None, 0, false);
        Arc::get_mut(&mut song).unwrap().bg_speed = 0.0;
        picture.update(Some(song.clone()), 0, false);
        assert!(picture.update(Some(song), 875, false).is_none());
    }

    #[test]
    fn overlapping_strokes_respect_the_lyric_opacity() {
        let mut canvas = RgbImage::new(192, 64);
        text(&mut canvas, &Picture::new().font, "A fita", 49.0, (0, 48), 0.43);
        // Even the crossbar of the A must be no brighter than 43% white.
        assert_eq!(canvas.as_raw().iter().copied().max(), Some(109));
    }

    #[test]
    fn square_art_is_preserved_and_lines_follow_the_song_clock() {
        let cover_image = egui::ColorImage::from_rgb([1, 1], &[35, 40, 50]);
        let song = Arc::new(Song {
            cover: Some(Arc::new(cover_image)), offset: 500,
            lines: vec![(1000, "First".into()), (2000, "Second".into())], ..Default::default()
        });
        assert_eq!(cover(&song).get_pixel(100, 100).0, [35, 40, 50]);
        let mut picture = Picture::new();
        for (ms, count) in [(0, 0), (1499, 0), (1500, 1), (2500, 2), (1800, 1)] {
            picture.update(Some(song.clone()), ms, false);
            assert_eq!(picture.last.unwrap().0, count);
        }
        assert!(picture.update(Some(song.clone()), 1800, false).is_none());
        let has_green = |canvas: &RgbImage, top| {
            (top..top + 50).any(|y| (LEFT as u32..700).any(|x| canvas.get_pixel(x, y).0 == GROOVA_GREEN))
        };
        assert!(has_green(&picture.canvas, 320));
        assert!(!has_green(&picture.canvas, 399));
        // Every frame in a 400 ms scroll should move, even within a single
        // 100 ms mixer chunk. Once settled, reuse the picture until it changes.
        for frame in 0..=12 {
            assert!(picture.update(Some(song.clone()), 2500 + frame * 1000 / 30, false).is_some());
        }
        assert!(picture.update(Some(song), 2950, false).is_none());
        assert!(!has_green(&picture.canvas, 241));
        assert!(has_green(&picture.canvas, 320));
        assert!(picture.update(None, 0, false).is_some());
        assert!(picture.rows.is_empty());
    }
}
