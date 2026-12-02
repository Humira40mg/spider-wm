//! The bar: lays widgets out horizontally and renders them to a canvas.
//! The window manager only creates the X window and forwards clicks.

use crate::color::Color;
use crate::draw::Canvas;
use crate::state::WmState;
use crate::theme::Theme;
use crate::widget::{DrawCtx, Length, Widget, WidgetAction};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
}

/// Visual options of a bar.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct BarStyle {
    pub height: u32,
    pub position: BarPosition,
    /// Defaults to the theme background.
    pub background: Option<Color>,
    /// Optional horizontal gradient instead of a flat background.
    pub gradient: Option<[Color; 2]>,
    /// Outer margin [top, right, bottom, left]: a non-zero margin gives a
    /// floating bar.
    pub margin: [i32; 4],
    /// Corner radius (rounded floating bar, uses the SHAPE extension).
    pub radius: f32,
    pub border_width: f32,
    pub border_color: Option<Color>,
    /// Horizontal padding inside the bar.
    pub padding: f32,
    /// Space between widgets.
    pub spacing: f32,
}

impl Default for BarStyle {
    fn default() -> Self {
        BarStyle {
            height: 28,
            position: BarPosition::Top,
            background: None,
            gradient: None,
            margin: [0, 0, 0, 0],
            radius: 0.0,
            border_width: 0.0,
            border_color: None,
            padding: 4.0,
            spacing: 2.0,
        }
    }
}

impl BarStyle {
    /// Space reserved on the screen edge (height + vertical margins).
    pub fn reserved(&self) -> u32 {
        self.height + (self.margin[0] + self.margin[2]).max(0) as u32
    }
}

pub struct Bar {
    pub style: BarStyle,
    pub theme: Theme,
    widgets: Vec<Box<dyn Widget>>,
    spans: Vec<(f32, f32)>,
    canvas: Canvas,
    /// The bar without widgets, used to repaint a single widget.
    background: Canvas,
    width: u32,
    changed: Vec<bool>,
}

impl Bar {
    pub fn new(style: BarStyle, theme: Theme, widgets: Vec<Box<dyn Widget>>) -> Self {
        let h = style.height;
        let n = widgets.len();
        Bar {
            style,
            theme,
            widgets,
            spans: Vec::new(),
            canvas: Canvas::new(1, h),
            background: Canvas::new(1, h),
            width: 0,
            changed: vec![true; n],
        }
    }

    pub fn widgets_mut(&mut self) -> &mut Vec<Box<dyn Widget>> {
        &mut self.widgets
    }

    /// Polls every widget; returns true if any needs a redraw.
    pub fn poll(&mut self, state: &WmState) -> bool {
        let mut any = false;
        for (w, c) in self.widgets.iter_mut().zip(self.changed.iter_mut()) {
            if w.poll(state) {
                *c = true;
                any = true;
            }
        }
        any
    }

    /// Forces every widget to be redrawn at the next `render_damage`.
    pub fn mark_all_changed(&mut self) {
        self.changed.iter_mut().for_each(|c| *c = true);
    }

    /// Soonest time a widget wants to be polled again (animations).
    pub fn next_poll(&self) -> Option<Duration> {
        self.widgets.iter().filter_map(|w| w.next_poll()).min()
    }

    fn layout(&mut self, width: f32, state: &WmState) {
        let ctx = DrawCtx { theme: &self.theme, state, height: self.style.height as f32 };
        let lens: Vec<Length> = self.widgets.iter_mut().map(|w| w.length(&ctx)).collect();
        let visible = lens.iter().filter(|l| **l != Length::Fixed(0.0)).count();
        let fixed: f32 = lens.iter().map(|l| if let Length::Fixed(w) = l { *w } else { 0.0 }).sum();
        let n_stretch = lens.iter().filter(|l| **l == Length::Stretch).count();
        let gaps = self.style.spacing * visible.saturating_sub(1) as f32;
        let avail = width - 2.0 * self.style.padding - fixed - gaps;
        let sw = if n_stretch > 0 { (avail / n_stretch as f32).max(0.0) } else { 0.0 };
        self.spans.clear();
        let mut x = self.style.padding;
        for l in lens {
            let w = match l {
                Length::Fixed(w) => w,
                Length::Stretch => sw.floor(),
            };
            self.spans.push((x, w));
            if w > 0.0 {
                x += w + self.style.spacing;
            }
        }
    }

    fn paint_background(&mut self, width: u32) {
        let h = self.style.height;
        self.background.resize(width, h);
        let s = &self.style;
        let bg = s.background.unwrap_or(self.theme.bg);
        let (w, hf) = (width as f32, h as f32);
        let cv = &mut self.background;
        if s.radius > 0.0 {
            cv.clear(Color::TRANSPARENT);
        } else {
            cv.clear(bg);
        }
        if let Some([a, b]) = s.gradient {
            cv.fill_gradient(0.0, 0.0, w, hf, s.radius, a, b, false);
        } else if s.radius > 0.0 {
            cv.fill_rounded_rect(0.0, 0.0, w, hf, s.radius, bg);
        }
        if s.border_width > 0.0 {
            let bc = s.border_color.unwrap_or(self.theme.accent);
            cv.stroke_rounded_rect(0.0, 0.0, w, hf, s.radius, s.border_width, bc);
        }
    }

    /// Lays out and renders all widgets.
    pub fn render(&mut self, width: u32, state: &WmState) -> &Canvas {
        if width != self.width || self.background.width() != width {
            self.paint_background(width);
        }
        self.width = width;
        self.layout(width as f32, state);
        self.canvas = Canvas { pixmap: self.background.pixmap.clone() };
        let ctx = DrawCtx { theme: &self.theme, state, height: self.style.height as f32 };
        for (wdg, (x, ww)) in self.widgets.iter_mut().zip(self.spans.iter()) {
            if *ww > 0.0 {
                wdg.draw(&mut self.canvas, *x, *ww, &ctx);
            }
        }
        self.changed.iter_mut().for_each(|c| *c = false);
        &self.canvas
    }

    /// Redraws only the widgets that changed since the last render, when the
    /// layout did not move. Returns the damaged spans `(x, w)` in pixels, or
    /// `None` when everything was redrawn (the caller must upload the whole
    /// canvas).
    pub fn render_damage(&mut self, width: u32, state: &WmState) -> Option<Vec<(u32, u32)>> {
        if width != self.width || self.spans.is_empty() {
            self.render(width, state);
            return None;
        }
        let old = self.spans.clone();
        self.layout(width as f32, state);
        if self.spans != old {
            self.render(width, state);
            return None;
        }
        let ctx = DrawCtx { theme: &self.theme, state, height: self.style.height as f32 };
        let h = self.style.height;
        let mut damage = Vec::new();
        for (i, (wdg, (x, w))) in self.widgets.iter_mut().zip(self.spans.iter()).enumerate() {
            if !self.changed[i] || *w <= 0.0 {
                continue;
            }
            let x0 = x.floor().max(0.0) as u32;
            let x1 = ((x + w).ceil() as u32).min(width);
            self.canvas.copy_from(&self.background, x0, 0, x1 - x0, h);
            wdg.draw(&mut self.canvas, *x, *w, &ctx);
            damage.push((x0, x1 - x0));
        }
        self.changed.iter_mut().for_each(|c| *c = false);
        Some(damage)
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn has_widget(&self, name: &str) -> bool {
        self.widgets.iter().any(|w| w.name() == name)
    }

    /// Bar-relative span `(x, w)` of the first widget named `name`.
    pub fn span_of(&self, name: &str) -> Option<(f32, f32)> {
        self.widgets.iter().zip(self.spans.iter()).find(|(w, _)| w.name() == name).map(|(_, s)| *s)
    }

    /// Dispatches a click at bar-relative `x`. Returns the action and the
    /// span `(x, w)` of the widget that was clicked (to anchor popups).
    pub fn click(&mut self, x: f32, button: u8, state: &WmState) -> Option<(WidgetAction, (f32, f32))> {
        let ctx = DrawCtx { theme: &self.theme, state, height: self.style.height as f32 };
        for (i, (wdg, (sx, sw))) in self.widgets.iter_mut().zip(self.spans.iter()).enumerate() {
            if *sw > 0.0 && x >= *sx && x < sx + sw {
                // A click usually changes what the widget shows.
                self.changed[i] = true;
                return wdg.click(button, x - sx, &ctx).map(|a| (a, (*sx, *sw)));
            }
        }
        None
    }
}
