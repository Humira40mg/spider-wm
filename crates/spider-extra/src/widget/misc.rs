use super::{DrawCtx, Length, Widget, WidgetAction};
use crate::color::Color;
use crate::draw::Canvas;
use crate::state::WmState;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

/// Empty space; `None` = stretch.
pub struct Spacer(pub Option<f32>);

impl Widget for Spacer {
    fn name(&self) -> &str {
        "spacer"
    }
    fn length(&mut self, _: &DrawCtx) -> Length {
        self.0.map(Length::Fixed).unwrap_or(Length::Stretch)
    }
    fn poll(&mut self, _: &WmState) -> bool {
        false
    }
    fn draw(&mut self, _: &mut Canvas, _: f32, _: f32, _: &DrawCtx) {}
}

/// Vertical separator line.
pub struct Separator {
    pub color: Option<Color>,
    pub padding: f32,
    pub line_width: f32,
    /// Fraction of the bar height covered by the line.
    pub size_percent: f32,
}

impl Default for Separator {
    fn default() -> Self {
        Separator { color: None, padding: 6.0, line_width: 1.0, size_percent: 0.6 }
    }
}

impl Widget for Separator {
    fn name(&self) -> &str {
        "sep"
    }
    fn length(&mut self, _: &DrawCtx) -> Length {
        Length::Fixed(self.padding * 2.0 + self.line_width)
    }
    fn poll(&mut self, _: &WmState) -> bool {
        false
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        let h = ctx.height * self.size_percent;
        let cx = (x + w / 2.0).floor() + 0.5;
        let y0 = (ctx.height - h) / 2.0;
        cv.line(cx, y0, cx, y0 + h, self.line_width, self.color.unwrap_or(ctx.theme.dim));
    }
}

/// A PNG image (launcher icon, logo…), scaled to the bar height.
pub struct Image {
    pub image: Option<Arc<Pixmap>>,
    pub padding: f32,
    pub on_click: Option<WidgetAction>,
}

impl Image {
    pub fn from_png(path: &str) -> Self {
        let path = crate::popup::expand_home(path);
        Image { image: Pixmap::load_png(&path).ok().map(Arc::new), padding: 4.0, on_click: None }
    }
    pub fn on_click(mut self, a: WidgetAction) -> Self {
        self.on_click = Some(a);
        self
    }
}

impl Widget for Image {
    fn name(&self) -> &str {
        "image"
    }
    fn length(&mut self, ctx: &DrawCtx) -> Length {
        match &self.image {
            Some(i) => {
                let h = ctx.height - 2.0 * self.padding;
                Length::Fixed(h * i.width() as f32 / i.height() as f32 + 2.0 * self.padding)
            }
            None => Length::Fixed(0.0),
        }
    }
    fn poll(&mut self, _: &WmState) -> bool {
        false
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        if let Some(i) = &self.image {
            let p = self.padding;
            cv.draw_image(i, x + p, p, w - 2.0 * p, ctx.height - 2.0 * p);
        }
    }
    fn click(&mut self, b: u8, _: f32, _: &DrawCtx) -> Option<WidgetAction> {
        if b == 1 { self.on_click.clone() } else { None }
    }
}

/// An analogue clock face drawn with vector shapes (from qtile-extras).
pub struct AnalogueClock {
    pub face: Option<Color>,
    pub hands: Option<Color>,
    pub second_hand: bool,
    last: Option<Instant>,
}

impl Default for AnalogueClock {
    fn default() -> Self {
        AnalogueClock { face: None, hands: None, second_hand: true, last: None }
    }
}

impl Widget for AnalogueClock {
    fn name(&self) -> &str {
        "analogue_clock"
    }
    fn length(&mut self, ctx: &DrawCtx) -> Length {
        Length::Fixed(ctx.height + 4.0)
    }
    fn poll(&mut self, _: &WmState) -> bool {
        if self.last.is_none_or(|l| l.elapsed() >= Duration::from_secs(1)) {
            self.last = Some(Instant::now());
            return true;
        }
        false
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        use chrono::Timelike;
        let now = chrono::Local::now();
        let r = ctx.height / 2.0 - 3.0;
        let (cx, cy) = (x + w / 2.0, ctx.height / 2.0);
        cv.fill_circle(cx, cy, r, self.face.unwrap_or(ctx.theme.dim));
        let hand = self.hands.unwrap_or(ctx.theme.fg);
        let mut draw_hand = |frac: f32, len: f32, width: f32, c: Color| {
            let a = frac * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            cv.line(cx, cy, cx + a.cos() * r * len, cy + a.sin() * r * len, width, c);
        };
        let (h, m, s) = (now.hour() % 12, now.minute(), now.second());
        draw_hand((h as f32 + m as f32 / 60.0) / 12.0, 0.5, 2.0, hand);
        draw_hand((m as f32 + s as f32 / 60.0) / 60.0, 0.8, 1.5, hand);
        if self.second_hand {
            draw_hand(s as f32 / 60.0, 0.85, 1.0, ctx.theme.accent);
        }
    }
}
