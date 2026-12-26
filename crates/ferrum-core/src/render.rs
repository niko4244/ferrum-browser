//! Software rasterizer: paints the layout tree into an RGBA buffer using
//! fontdue glyph coverage. No GPU or platform toolkit is needed.

use crate::css::{Color, Style};
use crate::error::BrowserError;
use crate::layout::{LayoutBox, LineBox, LinkArea, RenderTree, TextMeasurer, TextRun};
use fontdue::{Font, FontSettings};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct FontSet {
    regular: Font,
    bold: Font,
    mono: Font,
}

impl std::fmt::Debug for FontSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontSet").finish_non_exhaustive()
    }
}

impl FontSet {
    /// Load fonts bundled with the repository (`assets/fonts`).
    pub fn load_default() -> Result<Self, BrowserError> {
        Self::load_from(default_font_dir())
    }

    pub fn load_from(directory: impl AsRef<Path>) -> Result<Self, BrowserError> {
        let directory = directory.as_ref();
        let regular = load_font(&directory.join("DejaVuSans.ttf"))?;
        let bold = load_font(&directory.join("DejaVuSans-Bold.ttf")).unwrap_or_else(|_| regular.clone());
        let mono = load_font(&directory.join("DejaVuSansMono.ttf")).unwrap_or_else(|_| regular.clone());
        Ok(Self { regular, bold, mono })
    }

    fn font(&self, style: &Style) -> &Font {
        if style.mono {
            &self.mono
        } else if style.bold {
            &self.bold
        } else {
            &self.regular
        }
    }
}

fn default_font_dir() -> PathBuf {
    if let Ok(directory) = std::env::var("FERRUM_FONT_DIR") {
        return PathBuf::from(directory);
    }
    let manifest_relative = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    if manifest_relative.join("DejaVuSans.ttf").is_file() {
        return manifest_relative;
    }
    let executable_relative = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|parent| parent.join("assets/fonts")))
        .unwrap_or_else(|| PathBuf::from("assets/fonts"));
    executable_relative
}

fn load_font(path: &Path) -> Result<Font, BrowserError> {
    let bytes = std::fs::read(path)
        .map_err(|error| BrowserError::new(format!("cannot read font {}: {error}", path.display())))?;
    Font::from_bytes(bytes.as_slice(), FontSettings::default())
        .map_err(|error| BrowserError::new(format!("cannot parse font {}: {error}", path.display())))
}

impl TextMeasurer for FontSet {
    fn measure(&self, text: &str, style: &Style) -> f32 {
        let font = self.font(style);
        let px = style.font_size.max(1.0);
        let mut width = 0.0f32;
        for ch in text.chars() {
            if ch == '\t' {
                width += font.metrics(' ', px).advance_width * 4.0;
            } else if ch == '\n' || ch == '\r' {
                continue;
            } else {
                width += font.metrics(ch, px).advance_width;
            }
        }
        width
    }
}

#[derive(Clone, Debug)]
pub struct PaintOutput {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub links: Vec<LinkArea>,
}

/// Paint the tree to an RGBA8 buffer. The image is `min_height` at minimum
/// (the visible viewport) and `max_height` at most.
pub fn paint_tree(
    tree: &RenderTree,
    fonts: &FontSet,
    min_height: u32,
    max_height: u32,
) -> PaintOutput {
    let width = tree.width.max(1);
    let max_height = max_height.max(min_height).max(1);
    let height = (tree.content_height.ceil() as u32 + 8).clamp(min_height.max(1), max_height);
    let mut pixmap = Pixmap::new(width, height);
    pixmap.fill(Color::WHITE);
    paint_box(&mut pixmap, &tree.root, fonts);
    PaintOutput {
        width,
        height,
        pixels: pixmap.into_pixels(),
        links: tree.links.clone(),
    }
}

struct Pixmap {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Pixmap {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![255; width as usize * height as usize * 4],
        }
    }

    fn fill(&mut self, color: Color) {
        let [r, g, b, a] = premultiply(color);
        for pixel in self.pixels.chunks_exact_mut(4) {
            pixel[0] = r;
            pixel[1] = g;
            pixel[2] = b;
            pixel[3] = a;
        }
    }

    fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Alpha-blend a straight-alpha colour onto an opaque or non-opaque pixel.
    fn blend(&mut self, x: i32, y: i32, color: Color, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let alpha = (color.a as f32 / 255.0) * coverage.clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        let index = ((y as u32 * self.width + x as u32) * 4) as usize;
        let inverse = 1.0 - alpha;
        self.pixels[index] = (color.r as f32 * alpha + self.pixels[index] as f32 * inverse).round() as u8;
        self.pixels[index + 1] =
            (color.g as f32 * alpha + self.pixels[index + 1] as f32 * inverse).round() as u8;
        self.pixels[index + 2] =
            (color.b as f32 * alpha + self.pixels[index + 2] as f32 * inverse).round() as u8;
        self.pixels[index + 3] = 255;
    }

    fn fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        if width <= 0.0 || height <= 0.0 || color.a == 0 {
            return;
        }
        let left = x.floor().max(0.0) as i32;
        let top = y.floor().max(0.0) as i32;
        let right = ((x + width).ceil()).min(self.width as f32) as i32;
        let bottom = ((y + height).ceil()).min(self.height as f32) as i32;
        if left >= right || top >= bottom {
            return;
        }
        let alpha = color.a as f32 / 255.0;
        if alpha >= 0.999 {
            for row in top..bottom {
                let start = (row as u32 * self.width) as usize * 4 + left as usize * 4;
                let end = start + (right - left) as usize * 4;
                for pixel in self.pixels[start..end].chunks_exact_mut(4) {
                    pixel[0] = color.r;
                    pixel[1] = color.g;
                    pixel[2] = color.b;
                    pixel[3] = 255;
                }
            }
        } else {
            let inverse = 1.0 - alpha;
            for row in top..bottom {
                for column in left..right {
                    let index = ((row as u32 * self.width + column as u32) * 4) as usize;
                    self.pixels[index] =
                        (color.r as f32 * alpha + self.pixels[index] as f32 * inverse).round() as u8;
                    self.pixels[index + 1] =
                        (color.g as f32 * alpha + self.pixels[index + 1] as f32 * inverse).round() as u8;
                    self.pixels[index + 2] =
                        (color.b as f32 * alpha + self.pixels[index + 2] as f32 * inverse).round() as u8;
                }
            }
        }
    }
}

fn premultiply(color: Color) -> [u8; 4] {
    if color.a == 255 {
        [color.r, color.g, color.b, 255]
    } else {
        let alpha = color.a as f32 / 255.0;
        [
            (color.r as f32 * alpha).round() as u8,
            (color.g as f32 * alpha).round() as u8,
            (color.b as f32 * alpha).round() as u8,
            color.a,
        ]
    }
}

fn paint_box(pixmap: &mut Pixmap, layout: &LayoutBox, fonts: &FontSet) {
    let rect = layout.rect;
    if let Some(background) = layout.style.background {
        pixmap.fill_rect(rect.x, rect.y, rect.width, rect.height, background);
    }
    if layout.style.border_width > 0.0 {
        let width = layout.style.border_width.min(rect.width / 2.0).min(rect.height / 2.0).max(0.0);
        let color = layout.style.border_color;
        if layout.tag == "hr" {
            pixmap.fill_rect(rect.x, rect.y, rect.width, width.max(1.0), color);
        } else if width > 0.0 {
            pixmap.fill_rect(rect.x, rect.y, rect.width, width, color);
            pixmap.fill_rect(rect.x, rect.bottom() - width, rect.width, width, color);
            pixmap.fill_rect(rect.x, rect.y, width, rect.height, color);
            pixmap.fill_rect(rect.right() - width, rect.y, width, rect.height, color);
        }
    }
    for line in &layout.lines {
        paint_line(pixmap, line, fonts);
    }
    for child in &layout.children {
        paint_box(pixmap, child, fonts);
    }
}

fn paint_line(pixmap: &mut Pixmap, line: &LineBox, fonts: &FontSet) {
    for run in &line.runs {
        paint_run(pixmap, run, fonts);
    }
}

fn paint_run(pixmap: &mut Pixmap, run: &TextRun, fonts: &FontSet) {
    if run.text.is_empty() {
        return;
    }
    let font = if run.style.mono {
        &fonts.mono
    } else if run.style.bold {
        &fonts.bold
    } else {
        &fonts.regular
    };
    let px = run.style.font_size.max(1.0);
    let mut pen_x = run.x;
    for ch in run.text.chars() {
        if ch == ' ' || ch == '\u{a0}' {
            pen_x += font.metrics(' ', px).advance_width;
            continue;
        }
        if ch == '\t' {
            pen_x += font.metrics(' ', px).advance_width * 4.0;
            continue;
        }
        if ch == '\n' || ch == '\r' {
            continue;
        }
        let (metrics, bitmap) = font.rasterize(ch, px);
        let glyph_x = (pen_x + metrics.xmin as f32).round() as i32;
        let glyph_y = (run.baseline - metrics.ymin as f32 - metrics.height as f32).round() as i32;
        if metrics.width > 0 && metrics.height > 0 {
            for row in 0..metrics.height {
                let py = glyph_y + row as i32;
                for column in 0..metrics.width {
                    let coverage = bitmap[row * metrics.width + column];
                    if coverage != 0 {
                        pixmap.blend(glyph_x + column as i32, py, run.style.color, coverage as f32 / 255.0);
                    }
                }
            }
        }
        pen_x += metrics.advance_width;
    }
    if run.style.underline {
        let thickness = (px / 14.0).max(1.0).round();
        pixmap.fill_rect(run.x, run.baseline + (px * 0.11).round(), run.width, thickness, run.style.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_non_white_pixels() {
        let fonts = FontSet::load_default().expect("bundled fonts");
        let html = r#"<html><head><style>body{margin:0;background:#f5f5f5}h1{color:#c00}</style></head><body><h1>Hello Ferrum</h1></body></html>"#;
        let doc = crate::dom::Document::parse(html, "https://example.test/");
        let sheet = crate::css::Stylesheet::parse("body{margin:0;background:#f5f5f5}h1{color:#c00}");
        let tree = crate::layout::layout_document(&doc, &sheet, 640, &fonts).unwrap();
        let painted = paint_tree(&tree, &fonts, 320, 4000);
        assert_eq!(painted.width, 640);
        assert!(painted.height >= 320);
        assert_eq!(painted.pixels.len(), (painted.width * painted.height * 4) as usize);
        let has_red = painted
            .pixels
            .chunks_exact(4)
            .any(|pixel| pixel[0] > 120 && pixel[1] < 80 && pixel[2] < 80);
        assert!(has_red, "heading text should paint red pixels");
    }
}
