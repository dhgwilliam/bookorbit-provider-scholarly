//! Generated typographic covers: a deterministic 600x900 PNG per work, plus
//! the 128x128 provider icon. No upstream has cover art for journal articles,
//! and scraping publisher pages is both brittle and against most terms, so we
//! draw a simple journal-style card from the metadata we already have.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::ImageEncoder;
use image::{Rgb, RgbImage};
use imageproc::drawing::draw_text_mut;
use sha2::{Digest, Sha256};

pub const COVER_WIDTH: u32 = 600;
pub const COVER_HEIGHT: u32 = 900;
pub const ICON_SIZE: u32 = 128;

const PALETTES: [[u8; 3]; 6] = [
    [15, 23, 42],
    [28, 25, 23],
    [20, 83, 45],
    [59, 7, 100],
    [127, 29, 29],
    [23, 37, 84],
];
const ACCENTS: [[u8; 3]; 6] = [
    [56, 189, 248],
    [245, 158, 11],
    [134, 239, 172],
    [192, 132, 252],
    [252, 165, 165],
    [147, 197, 253],
];

#[derive(Debug, Clone)]
pub struct CoverMeta {
    pub title: String,
    pub source: Option<String>,
    pub authors: String,
    pub year: Option<String>,
}

pub struct CoverRenderer {
    font: FontArc,
    bold: FontArc,
}

impl CoverRenderer {
    #[allow(clippy::new_without_default)] // panics on bad bundled fonts; not Default
    pub fn new() -> Self {
        let font = FontArc::try_from_slice(include_bytes!("../assets/DejaVuSans.ttf") as &[u8])
            .expect("bundled DejaVuSans.ttf");
        let bold = FontArc::try_from_slice(include_bytes!("../assets/DejaVuSans-Bold.ttf") as &[u8])
            .expect("bundled DejaVuSans-Bold.ttf");
        Self { font, bold }
    }

    pub fn render_cover(&self, meta: &CoverMeta) -> Vec<u8> {
        let idx = palette_index(meta);
        let bg = PALETTES[idx];
        let accent = ACCENTS[idx];
        let mut img = RgbImage::from_pixel(COVER_WIDTH, COVER_HEIGHT, Rgb(bg));
        for y in 0..10 {
            for x in 0..COVER_WIDTH {
                img.put_pixel(x, y, Rgb(accent));
            }
        }
        let white = Rgb([245u8, 245, 245]);
        let muted = Rgb([190u8, 192, 200]);

        let mut y = 88i32;
        if let Some(source) = &meta.source {
            for line in wrap(&self.font, source, 26.0, 520.0, 1) {
                draw_text_mut(&mut img, muted, 40, y, PxScale::from(26.0), &self.font, &line);
                y += 38;
            }
            y += 44;
        }
        for line in wrap(&self.bold, &meta.title, 44.0, 520.0, 9) {
            draw_text_mut(&mut img, white, 40, y, PxScale::from(44.0), &self.bold, &line);
            y += 58;
        }
        y += 28;
        for line in wrap(&self.font, &meta.authors, 26.0, 520.0, 4) {
            draw_text_mut(&mut img, muted, 40, y, PxScale::from(26.0), &self.font, &line);
            y += 38;
        }
        if let Some(year) = &meta.year {
            draw_text_mut(
                &mut img,
                muted,
                40,
                (COVER_HEIGHT - 76) as i32,
                PxScale::from(30.0),
                &self.bold,
                year,
            );
        }

        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                img.as_raw(),
                COVER_WIDTH,
                COVER_HEIGHT,
                image::ExtendedColorType::Rgb8,
            )
            .expect("png encode");
        out
    }

    pub fn render_icon(&self) -> Vec<u8> {
        let mut img = RgbImage::from_pixel(ICON_SIZE, ICON_SIZE, Rgb([15, 23, 42]));
        for y in 0..ICON_SIZE {
            for x in 0..12 {
                img.put_pixel(x, y, Rgb([56, 189, 248]));
            }
        }
        let glyph = "¶";
        let scale = PxScale::from(76.0);
        let scaled = self.bold.as_scaled(scale);
        let width = glyph
            .chars()
            .map(|c| scaled.h_advance(scaled.font().glyph_id(c)))
            .sum::<f32>();
        let ascent = scaled.ascent();
        let descent = scaled.descent();
        let x = ((ICON_SIZE as f32 - width) / 2.0).round() as i32;
        let y = ((ICON_SIZE as f32 - (ascent - descent)) / 2.0).round() as i32
            - descent.round() as i32;
        draw_text_mut(&mut img, Rgb([245, 245, 245]), x, y, scale, &self.bold, glyph);

        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                img.as_raw(),
                ICON_SIZE,
                ICON_SIZE,
                image::ExtendedColorType::Rgb8,
            )
            .expect("png encode");
        out
    }
}

fn palette_index(meta: &CoverMeta) -> usize {
    let mut hasher = Sha256::new();
    hasher.update(meta.title.as_bytes());
    hasher.finalize()[0] as usize % PALETTES.len()
}

fn wrap(font: &FontArc, text: &str, px: f32, max_width: f32, max_lines: usize) -> Vec<String> {
    let scaled = font.as_scaled(PxScale::from(px));
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let candidate = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        let width = measure(&scaled, &candidate);
        if width > max_width && !cur.is_empty() {
            lines.push(cur);
            cur = word.to_string();
        } else {
            cur = candidate;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while measure(&scaled, &format!("{last}…")) > max_width {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}

fn measure<F: Font>(scaled: &impl ScaleFont<F>, s: &str) -> f32 {
    s.chars()
        .map(|c| scaled.h_advance(scaled.font().glyph_id(c)))
        .sum()
}
