//! Software canvas: shapes via tiny-skia, text via ttf-parser outlines (see `font`).

use crate::color::Color;
use crate::font::{font_set, FontSet};
use std::sync::Arc;
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
    SpreadMode, Stroke, Transform,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Font family, pixel size and colour of a piece of text.
#[derive(Clone, Debug)]
pub struct TextStyle {
    pub family: String,
    pub size: f32,
    pub color: Color,
}

impl TextStyle {
    pub fn new(family: impl Into<String>, size: f32, color: Color) -> Self {
        TextStyle { family: family.into(), size, color }
    }
    pub fn fonts(&self) -> Arc<FontSet> {
        font_set(&self.family)
    }
}

/// Width in pixels of `text` rendered with `style`.
pub fn measure_text(text: &str, style: &TextStyle) -> f32 {
    let fs = style.fonts();
    text.chars().map(|c| fs.advance(c, style.size)).sum()
}

/// Truncates `text` with an ellipsis so it fits in `max_w` pixels.
pub fn ellipsize(text: &str, style: &TextStyle, max_w: f32) -> String {
    if measure_text(text, style) <= max_w {
        return text.to_string();
    }
    let fs = style.fonts();
    let ell = fs.advance('…', style.size);
    let mut w = 0.0;
    let mut out = String::new();
    for c in text.chars() {
        let a = fs.advance(c, style.size);
        if w + a + ell > max_w {
            break;
        }
        w += a;
        out.push(c);
    }
    out.push('…');
    out
}

/// Greedy word wrap.
pub fn wrap_text(text: &str, style: &TextStyle, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && measure_text(&cand, style) > max_w {
                lines.push(std::mem::take(&mut line));
                line = word.to_string();
            } else {
                line = cand;
            }
        }
        lines.push(line);
    }
    lines
}

/// An RGBA (premultiplied) drawing surface.
pub struct Canvas {
    pub pixmap: Pixmap,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Canvas { pixmap: Pixmap::new(w.max(1), h.max(1)).expect("canvas size") }
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w.max(1) != self.width() || h.max(1) != self.height() {
            *self = Canvas::new(w, h);
        }
    }

    fn paint(c: Color) -> Paint<'static> {
        let mut p = Paint::default();
        p.set_color(c.to_skia());
        p.anti_alias = true;
        p
    }

    pub fn clear(&mut self, c: Color) {
        self.pixmap.fill(c.to_skia());
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            self.pixmap.fill_rect(r, &Self::paint(c), Transform::identity(), None);
        }
    }

    fn rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let mut pb = PathBuilder::new();
        if r <= 0.0 {
            pb.push_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?);
            return pb.finish();
        }
        // Cubic approximation of quarter circles.
        let k = r * 0.552_284_8;
        pb.move_to(x + r, y);
        pb.line_to(x + w - r, y);
        pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
        pb.line_to(x + w, y + h - r);
        pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
        pb.line_to(x + r, y + h);
        pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
        pb.line_to(x, y + r);
        pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
        pb.close();
        pb.finish()
    }

    pub fn fill_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        if let Some(p) = Self::rounded_path(x, y, w, h, r) {
            self.pixmap.fill_path(&p, &Self::paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_rounded_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Color) {
        let hw = width / 2.0;
        if let Some(p) = Self::rounded_path(x + hw, y + hw, w - width, h - width, r - hw) {
            let s = Stroke { width, ..Default::default() };
            self.pixmap.stroke_path(&p, &Self::paint(c), &s, Transform::identity(), None);
        }
    }

    /// Vertical (`vertical = true`) or horizontal gradient, optionally rounded.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_gradient(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c0: Color, c1: Color, vertical: bool) {
        let end = if vertical { Point::from_xy(x, y + h) } else { Point::from_xy(x + w, y) };
        let Some(shader) = LinearGradient::new(
            Point::from_xy(x, y),
            end,
            vec![GradientStop::new(0.0, c0.to_skia()), GradientStop::new(1.0, c1.to_skia())],
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        if let Some(path) = Self::rounded_path(x, y, w, h, r) {
            self.pixmap.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, c: Color) {
        if let Some(p) = PathBuilder::from_circle(cx, cy, r) {
            self.pixmap.fill_path(&p, &Self::paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        if let Some(p) = pb.finish() {
            self.pixmap.fill_path(&p, &Self::paint(c), FillRule::Winding, Transform::identity(), None);
        }
    }

    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, c: Color) {
        let mut pb = PathBuilder::new();
        pb.move_to(x0, y0);
        pb.line_to(x1, y1);
        if let Some(p) = pb.finish() {
            let s = Stroke { width, ..Default::default() };
            self.pixmap.stroke_path(&p, &Self::paint(c), &s, Transform::identity(), None);
        }
    }

    /// Polyline (used by graph widgets). When `fill` is set, the area under the
    /// line down to `base_y` is filled too.
    pub fn polyline(&mut self, pts: &[(f32, f32)], width: f32, c: Color, fill: Option<(Color, f32)>) {
        if pts.len() < 2 {
            return;
        }
        if let Some((fc, base_y)) = fill {
            let mut poly = pts.to_vec();
            poly.push((pts[pts.len() - 1].0, base_y));
            poly.push((pts[0].0, base_y));
            self.fill_polygon(&poly, fc);
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        if let Some(p) = pb.finish() {
            let s = Stroke { width, ..Default::default() };
            self.pixmap.stroke_path(&p, &Self::paint(c), &s, Transform::identity(), None);
        }
    }

    /// Composites another canvas (or a decoded image) at (x, y).
    pub fn draw_canvas(&mut self, other: &Canvas, x: i32, y: i32) {
        self.pixmap.draw_pixmap(x, y, other.pixmap.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    /// Draws a pixmap at its own size at (x, y).
    pub fn draw_pixmap(&mut self, img: &Pixmap, x: i32, y: i32) {
        self.pixmap.draw_pixmap(x, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }

    /// Draws a pixmap scaled to fit (w, h), keeping aspect ratio.
    pub fn draw_image(&mut self, img: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
        let s = (w / img.width() as f32).min(h / img.height() as f32);
        let dx = x + (w - img.width() as f32 * s) / 2.0;
        let dy = y + (h - img.height() as f32 * s) / 2.0;
        let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        self.pixmap.draw_pixmap(0, 0, img.as_ref(), &paint, Transform::from_row(s, 0.0, 0.0, s, dx, dy), None);
    }

    /// Draws one line of text with its baseline placed so the text is
    /// vertically centred on `cy`. Returns the advance width.
    pub fn draw_text(&mut self, text: &str, x: f32, cy: f32, style: &TextStyle) -> f32 {
        let fs = style.fonts();
        let (asc, desc) = fs.line_metrics(style.size);
        let baseline = (cy + (asc + desc) / 2.0).round();
        let mut pen = x;
        let (cw, ch) = (self.width() as i32, self.height() as i32);
        let col = style.color;
        let data = self.pixmap.data_mut();
        for c in text.chars() {
            let Some(g) = fs.glyph(c, style.size) else { continue };
            let m = &g.metrics;
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32) as i32;
            for row in 0..m.height as i32 {
                let py = gy + row;
                if py < 0 || py >= ch {
                    continue;
                }
                for colx in 0..m.width as i32 {
                    let px = gx + colx;
                    if px < 0 || px >= cw {
                        continue;
                    }
                    let cov = g.coverage[(row * m.width as i32 + colx) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let a = cov * col.a as u32 / 255;
                    let i = ((py * cw + px) * 4) as usize;
                    let inv = 255 - a;
                    data[i] = ((col.r as u32 * a + data[i] as u32 * inv) / 255) as u8;
                    data[i + 1] = ((col.g as u32 * a + data[i + 1] as u32 * inv) / 255) as u8;
                    data[i + 2] = ((col.b as u32 * a + data[i + 2] as u32 * inv) / 255) as u8;
                    data[i + 3] = (a + data[i + 3] as u32 * inv / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
        pen - x
    }

    /// Text aligned inside a horizontal span `[x, x + w)`, ellipsized if needed.
    pub fn draw_text_in(&mut self, text: &str, x: f32, w: f32, cy: f32, style: &TextStyle, align: Align) -> f32 {
        let t = ellipsize(text, style, w);
        let tw = measure_text(&t, style);
        let tx = match align {
            Align::Left => x,
            Align::Center => x + (w - tw) / 2.0,
            Align::Right => x + w - tw,
        };
        self.draw_text(&t, tx, cy, style)
    }

    /// Copies a rectangle of `src` (same position) into this canvas.
    pub fn copy_from(&mut self, src: &Canvas, x: u32, y: u32, w: u32, h: u32) {
        let (dw, sw) = (self.width() as usize, src.width() as usize);
        let x1 = (x + w).min(self.width()).min(src.width()) as usize;
        let y1 = (y + h).min(self.height()).min(src.height()) as usize;
        let (x, y) = (x as usize, y as usize);
        if x >= x1 || y >= y1 {
            return;
        }
        let s = src.pixmap.data();
        let d = self.pixmap.data_mut();
        for row in y..y1 {
            d[(row * dw + x) * 4..(row * dw + x1) * 4].copy_from_slice(&s[(row * sw + x) * 4..(row * sw + x1) * 4]);
        }
    }

    /// BGRX bytes of a sub-rectangle.
    pub fn to_bgrx_region(&self, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
        let cw = self.width() as usize;
        let data = self.pixmap.data();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for row in y as usize..(y + h) as usize {
            for px in data[(row * cw + x as usize) * 4..(row * cw + (x + w) as usize) * 4].as_chunks::<4>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        out
    }

    /// Converts to BGRX bytes (what a 24/32-bit X11 ZPixmap expects on
    /// little-endian servers) for the given row range.
    pub fn to_bgrx_rows(&self, y0: u32, y1: u32) -> Vec<u8> {
        let w = self.width() as usize;
        let src = &self.pixmap.data()[y0 as usize * w * 4..y1 as usize * w * 4];
        let mut out = Vec::with_capacity(src.len());
        for px in src.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        out
    }

    /// Alpha channel, used to build SHAPE masks for rounded windows.
    pub fn alpha_at(&self, x: u32, y: u32) -> u8 {
        self.pixmap.data()[((y * self.width() + x) * 4 + 3) as usize]
    }
}
