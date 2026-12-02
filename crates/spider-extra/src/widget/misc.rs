use super::{ClickHandler, DrawCtx, Length, Widget, WidgetAction};
use std::path::PathBuf;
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

/// An image (PNG, JPEG, WebP, SVG…) scaled to the bar height: launcher
/// icon, logo…
pub struct Image {
    path: PathBuf,
    image: Option<Arc<Pixmap>>,
    loaded_h: u32,
    pub padding: f32,
    pub on_click: Option<WidgetAction>,
}

impl Image {
    pub fn new(path: &str) -> Self {
        Image { path: crate::images::expand_home(path), image: None, loaded_h: 0, padding: 4.0, on_click: None }
    }
    /// Kept for compatibility: any format works.
    pub fn from_png(path: &str) -> Self {
        Self::new(path)
    }
    pub fn on_click(mut self, a: WidgetAction) -> Self {
        self.on_click = Some(a);
        self
    }
    pub fn padding(mut self, p: f32) -> Self {
        self.padding = p;
        self
    }
    fn ensure(&mut self, bar_h: f32) {
        let h = (bar_h - 2.0 * self.padding).max(1.0) as u32;
        if self.loaded_h != h {
            self.loaded_h = h;
            self.image = crate::images::load(&self.path, h * 8, h);
        }
    }
}

impl Widget for Image {
    fn name(&self) -> &str {
        "image"
    }
    fn length(&mut self, ctx: &DrawCtx) -> Length {
        self.ensure(ctx.height);
        match &self.image {
            Some(i) => Length::Fixed(i.width() as f32 + 2.0 * self.padding),
            None => Length::Fixed(0.0),
        }
    }
    fn poll(&mut self, _: &WmState) -> bool {
        false
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        self.ensure(ctx.height);
        if let Some(i) = &self.image {
            let p = self.padding;
            cv.draw_pixmap(i, (x + (w - i.width() as f32) / 2.0) as i32, p as i32);
        }
    }
    fn click(&mut self, b: u8, _: f32, _: &DrawCtx) -> Option<WidgetAction> {
        if b == 1 { self.on_click.clone() } else { None }
    }
}

/// Animated GIF in the bar (qtile-extras `AnimatedImage` / a `GifImage`
/// widget). Frames are pre-scaled with a Lanczos filter and only this widget
/// is redrawn at each frame.
pub struct AnimatedImage {
    path: PathBuf,
    pub margin: f32,
    /// Fixed frame interval (Qtile's `frame_interval`); None = GIF delays.
    pub frame_interval: Option<Duration>,
    /// Stop the animation on battery (resumes on AC power).
    pub pause_on_battery: bool,
    pub on_click: Option<ClickHandler>,
    frames: Vec<(Pixmap, Duration)>,
    loaded_h: u32,
    start: Instant,
    shown: usize,
    paused: Option<Duration>,
    power_check: Option<Instant>,
}

impl AnimatedImage {
    pub fn new(path: &str) -> Self {
        AnimatedImage {
            path: crate::images::expand_home(path),
            margin: 4.0,
            frame_interval: None,
            pause_on_battery: false,
            on_click: None,
            frames: Vec::new(),
            loaded_h: 0,
            start: Instant::now(),
            shown: 0,
            paused: None,
            power_check: None,
        }
    }
    pub fn margin(mut self, m: f32) -> Self {
        self.margin = m;
        self
    }
    pub fn frame_interval(mut self, d: Duration) -> Self {
        self.frame_interval = Some(d);
        self
    }
    pub fn pause_on_battery(mut self, b: bool) -> Self {
        self.pause_on_battery = b;
        self
    }
    pub fn on_click(mut self, a: WidgetAction) -> Self {
        self.on_click = Some(ClickHandler::Fixed(a));
        self
    }
    pub fn on_click_with(mut self, f: impl FnMut(&WmState) -> Option<WidgetAction> + 'static) -> Self {
        self.on_click = Some(ClickHandler::Dynamic(Box::new(f)));
        self
    }

    fn ensure(&mut self, bar_h: f32) {
        let h = (bar_h - 2.0 * self.margin).max(1.0) as u32;
        if self.loaded_h != h {
            self.loaded_h = h;
            self.frames = crate::images::gif_frames(&self.path, h * 8, h);
        }
    }

    fn delay(&self, i: usize) -> Duration {
        self.frame_interval.unwrap_or_else(|| {
            let d = self.frames[i].1;
            // Browsers treat tiny delays as 100 ms.
            if d < Duration::from_millis(20) { Duration::from_millis(100) } else { d }
        })
    }

    fn elapsed(&self) -> Duration {
        self.paused.unwrap_or_else(|| self.start.elapsed())
    }

    /// (frame index, time until the next frame)
    fn position(&self) -> (usize, Duration) {
        let n = self.frames.len();
        let cycle: Duration = (0..n).map(|i| self.delay(i)).sum();
        if cycle.is_zero() {
            return (0, Duration::from_secs(1));
        }
        let mut t = Duration::from_nanos((self.elapsed().as_nanos() % cycle.as_nanos()) as u64);
        for i in 0..n {
            let d = self.delay(i);
            if t < d {
                return (i, d - t);
            }
            t -= d;
        }
        (0, self.delay(0))
    }

    fn update_power(&mut self) {
        if !self.pause_on_battery || self.power_check.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        self.power_check = Some(Instant::now());
        let on_ac = crate::widget::sys::on_ac_power();
        match (on_ac, self.paused) {
            (false, None) => self.paused = Some(self.start.elapsed()),
            (true, Some(at)) => {
                self.start = Instant::now() - at;
                self.paused = None;
            }
            _ => {}
        }
    }
}

impl Widget for AnimatedImage {
    fn name(&self) -> &str {
        "animated_image"
    }
    fn length(&mut self, ctx: &DrawCtx) -> Length {
        self.ensure(ctx.height);
        match self.frames.first() {
            Some((f, _)) => Length::Fixed(f.width() as f32 + 2.0 * self.margin),
            None => Length::Fixed(0.0),
        }
    }
    fn poll(&mut self, _: &WmState) -> bool {
        if self.frames.is_empty() {
            return false;
        }
        self.update_power();
        let (i, _) = self.position();
        let changed = i != self.shown;
        self.shown = i;
        changed
    }
    fn next_poll(&self) -> Option<Duration> {
        if self.frames.len() < 2 {
            return None;
        }
        if self.paused.is_some() {
            return Some(Duration::from_secs(2));
        }
        Some(self.position().1)
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        self.ensure(ctx.height);
        if let Some((f, _)) = self.frames.get(self.shown) {
            cv.draw_pixmap(f, (x + (w - f.width() as f32) / 2.0) as i32, self.margin as i32);
        }
    }
    fn click(&mut self, b: u8, _: f32, ctx: &DrawCtx) -> Option<WidgetAction> {
        if b != 1 {
            return None;
        }
        match self.on_click.as_mut()? {
            ClickHandler::Fixed(a) => Some(a.clone()),
            ClickHandler::Dynamic(f) => f(ctx.state),
        }
    }
}

/// Reserves room in the bar for the system tray icons; the window manager
/// places the icons over it.
#[derive(Default)]
pub struct Systray {
    icons: usize,
}

impl Widget for Systray {
    fn name(&self) -> &str {
        "systray"
    }
    fn length(&mut self, ctx: &DrawCtx) -> Length {
        let s = ctx.state;
        if s.tray_icons == 0 {
            Length::Fixed(0.0)
        } else {
            Length::Fixed((s.tray_padding + s.tray_icons as u32 * (s.tray_icon_size + s.tray_padding)) as f32)
        }
    }
    fn poll(&mut self, s: &WmState) -> bool {
        let changed = s.tray_icons != self.icons;
        self.icons = s.tray_icons;
        changed
    }
    fn draw(&mut self, _: &mut Canvas, _: f32, _: f32, _: &DrawCtx) {}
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
