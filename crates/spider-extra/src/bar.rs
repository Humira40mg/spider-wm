//! The bar: lays widgets out horizontally and renders them to a canvas.
//! The window manager only creates the X window and forwards clicks.

use crate::color::Color;
use crate::draw::Canvas;
use crate::state::WmState;
use crate::theme::Theme;
use crate::widget::{DrawCtx, Length, Widget, WidgetAction};
use serde::{Deserialize, Serialize};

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
    width: u32,
}

impl Bar {
    pub fn new(style: BarStyle, theme: Theme, widgets: Vec<Box<dyn Widget>>) -> Self {
        let h = style.height;
        Bar { style, theme, widgets, spans: Vec::new(), canvas: Canvas::new(1, h), width: 0 }
    }

    pub fn widgets_mut(&mut self) -> &mut Vec<Box<dyn Widget>> {
        &mut self.widgets
    }

    /// Polls every widget; returns true if any needs a redraw.
    pub fn poll(&mut self, state: &WmState) -> bool {
        let mut changed = false;
        for w in self.widgets.iter_mut() {
            changed |= w.poll(state);
        }
        changed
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

    /// Lays out and renders all widgets.
    pub fn render(&mut self, width: u32, state: &WmState) -> &Canvas {
        self.width = width;
        let h = self.style.height;
        self.canvas.resize(width, h);
        self.layout(width as f32, state);
        let s = &self.style;
        let bg = s.background.unwrap_or(self.theme.bg);
        let (w, hf) = (width as f32, h as f32);
        if s.radius > 0.0 {
            self.canvas.clear(Color::TRANSPARENT);
        } else {
            self.canvas.clear(bg);
        }
        if let Some([a, b]) = s.gradient {
            self.canvas.fill_gradient(0.0, 0.0, w, hf, s.radius, a, b, false);
        } else if s.radius > 0.0 {
            self.canvas.fill_rounded_rect(0.0, 0.0, w, hf, s.radius, bg);
        }
        if s.border_width > 0.0 {
            let bc = s.border_color.unwrap_or(self.theme.accent);
            self.canvas.stroke_rounded_rect(0.0, 0.0, w, hf, s.radius, s.border_width, bc);
        }
        let ctx = DrawCtx { theme: &self.theme, state, height: hf };
        for (wdg, (x, ww)) in self.widgets.iter_mut().zip(self.spans.iter()) {
            if *ww > 0.0 {
                wdg.draw(&mut self.canvas, *x, *ww, &ctx);
            }
        }
        &self.canvas
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Dispatches a click at bar-relative `x`. Returns the action and the
    /// span `(x, w)` of the widget that was clicked (to anchor popups).
    pub fn click(&mut self, x: f32, button: u8, state: &WmState) -> Option<(WidgetAction, (f32, f32))> {
        let ctx = DrawCtx { theme: &self.theme, state, height: self.style.height as f32 };
        for (wdg, (sx, sw)) in self.widgets.iter_mut().zip(self.spans.iter()) {
            if *sw > 0.0 && x >= *sx && x < sx + sw {
                return wdg.click(button, x - sx, &ctx).map(|a| (a, (*sx, *sw)));
            }
        }
        None
    }
}
