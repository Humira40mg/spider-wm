//! Widget decorations (the qtile-extras feature): rounded backgrounds,
//! gradients, underlines, borders and powerline arrows around any widget.

use super::{DrawCtx, Length, Widget, WidgetAction};
use crate::color::Color;
use crate::draw::Canvas;
use crate::state::WmState;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerLineShape {
    #[default]
    ArrowRight,
    ArrowLeft,
    RoundedRight,
    RoundedLeft,
    ForwardSlash,
    BackSlash,
}

fn d_radius() -> f32 {
    8.0
}
fn d_pad() -> f32 {
    3.0
}
fn d_true() -> bool {
    true
}
fn d_width() -> f32 {
    2.0
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Decoration {
    /// Rounded rectangle behind the widget (filled, gradient or outline).
    Rect {
        #[serde(default)]
        color: Option<Color>,
        #[serde(default)]
        gradient: Option<[Color; 2]>,
        #[serde(default = "d_radius")]
        radius: f32,
        #[serde(default = "d_pad")]
        padding_y: f32,
        #[serde(default = "d_true")]
        filled: bool,
        #[serde(default = "d_width")]
        line_width: f32,
    },
    /// Line under the widget.
    Underline {
        #[serde(default)]
        color: Option<Color>,
        #[serde(default = "d_width")]
        width: f32,
    },
    /// Background with an arrow/slash/rounded edge on one side.
    Powerline {
        color: Color,
        #[serde(default)]
        shape: PowerLineShape,
    },
}

/// Wraps a widget and draws decorations behind it.
pub struct Decorated {
    pub inner: Box<dyn Widget>,
    pub decorations: Vec<Decoration>,
    /// Extra horizontal space added on both sides inside the decoration.
    pub padding_x: f32,
}

impl Decorated {
    pub fn new(inner: impl Widget + 'static) -> Self {
        Decorated { inner: Box::new(inner), decorations: Vec::new(), padding_x: 4.0 }
    }
    pub fn boxed(inner: Box<dyn Widget>) -> Self {
        Decorated { inner, decorations: Vec::new(), padding_x: 4.0 }
    }
    pub fn with(mut self, d: Decoration) -> Self {
        self.decorations.push(d);
        self
    }
    /// Shortcut for a filled rounded rectangle.
    pub fn rect(self, color: Color, radius: f32) -> Self {
        self.with(Decoration::Rect { color: Some(color), gradient: None, radius, padding_y: 3.0, filled: true, line_width: 2.0 })
    }
    pub fn gradient(self, c0: Color, c1: Color, radius: f32) -> Self {
        self.with(Decoration::Rect { color: None, gradient: Some([c0, c1]), radius, padding_y: 3.0, filled: true, line_width: 2.0 })
    }
    pub fn underline(self, color: Color) -> Self {
        self.with(Decoration::Underline { color: Some(color), width: 2.0 })
    }
    pub fn powerline(self, color: Color, shape: PowerLineShape) -> Self {
        self.with(Decoration::Powerline { color, shape })
    }

    fn arrow_w(&self, h: f32) -> f32 {
        if self.decorations.iter().any(|d| matches!(d, Decoration::Powerline { .. })) {
            (h / 2.0).ceil()
        } else {
            0.0
        }
    }
}

impl Widget for Decorated {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn length(&mut self, ctx: &DrawCtx) -> Length {
        match self.inner.length(ctx) {
            Length::Fixed(0.0) => Length::Fixed(0.0),
            Length::Fixed(w) => Length::Fixed(w + 2.0 * self.padding_x + self.arrow_w(ctx.height)),
            Length::Stretch => Length::Stretch,
        }
    }

    fn poll(&mut self, s: &WmState) -> bool {
        self.inner.poll(s)
    }

    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        if w <= 0.0 {
            return;
        }
        let h = ctx.height;
        let aw = self.arrow_w(h);
        for d in &self.decorations {
            match d {
                Decoration::Rect { color, gradient, radius, padding_y, filled, line_width } => {
                    let (y, rh) = (*padding_y, h - 2.0 * padding_y);
                    if let Some([a, b]) = gradient {
                        cv.fill_gradient(x, y, w - aw, rh, *radius, *a, *b, false);
                    } else {
                        let c = color.unwrap_or(ctx.theme.accent);
                        if *filled {
                            cv.fill_rounded_rect(x, y, w - aw, rh, *radius, c);
                        } else {
                            cv.stroke_rounded_rect(x, y, w - aw, rh, *radius, *line_width, c);
                        }
                    }
                }
                Decoration::Underline { color, width } => {
                    cv.fill_rect(x + 2.0, h - width - 1.0, w - aw - 4.0, *width, color.unwrap_or(ctx.theme.accent));
                }
                Decoration::Powerline { color, shape } => {
                    let c = *color;
                    match shape {
                        PowerLineShape::ArrowRight => {
                            cv.fill_rect(x, 0.0, w - aw, h, c);
                            cv.fill_polygon(&[(x + w - aw, 0.0), (x + w, h / 2.0), (x + w - aw, h)], c);
                        }
                        PowerLineShape::ArrowLeft => {
                            cv.fill_rect(x + aw, 0.0, w - aw, h, c);
                            cv.fill_polygon(&[(x + aw, 0.0), (x, h / 2.0), (x + aw, h)], c);
                        }
                        PowerLineShape::RoundedRight => {
                            cv.fill_rect(x, 0.0, w - aw, h, c);
                            cv.fill_circle(x + w - aw, h / 2.0, h / 2.0, c);
                        }
                        PowerLineShape::RoundedLeft => {
                            cv.fill_rect(x + aw, 0.0, w - aw, h, c);
                            cv.fill_circle(x + aw, h / 2.0, h / 2.0, c);
                        }
                        PowerLineShape::ForwardSlash => {
                            cv.fill_polygon(&[(x, h), (x + aw, 0.0), (x + w, 0.0), (x + w - aw, h)], c);
                        }
                        PowerLineShape::BackSlash => {
                            cv.fill_polygon(&[(x, 0.0), (x + w - aw, 0.0), (x + w, h), (x + aw, h)], c);
                        }
                    }
                }
            }
        }
        let left_shift = match self.decorations.iter().find_map(|d| match d {
            Decoration::Powerline { shape, .. } => Some(*shape),
            _ => None,
        }) {
            Some(PowerLineShape::ArrowLeft | PowerLineShape::RoundedLeft) => aw,
            Some(PowerLineShape::ForwardSlash | PowerLineShape::BackSlash) => aw / 2.0,
            _ => 0.0,
        };
        self.inner.draw(cv, x + self.padding_x + left_shift, w - 2.0 * self.padding_x - aw, ctx);
    }

    fn click(&mut self, b: u8, x: f32, ctx: &DrawCtx) -> Option<WidgetAction> {
        self.inner.click(b, x - self.padding_x, ctx)
    }

    fn next_poll(&self) -> Option<std::time::Duration> {
        self.inner.next_poll()
    }
}
