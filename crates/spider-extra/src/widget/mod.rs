//! Bar widgets.
//!
//! Every widget implements [`Widget`]. Most text widgets are just a
//! [`TextBox`] with a *source* closure, which makes writing your own a
//! one-liner:
//!
//! ```no_run
//! use spider_extra::widget::TextBox;
//! use std::time::Duration;
//! let uptime = TextBox::new("uptime")
//!     .source(Some(Duration::from_secs(60)), |_state| {
//!         std::fs::read_to_string("/proc/uptime")
//!             .ok()
//!             .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
//!             .map(|s| format!("up {}h", (s / 3600.0) as u64))
//!             .unwrap_or_default()
//!     });
//! ```
//!
//! For full control (custom drawing, mouse handling) implement [`Widget`]
//! yourself; see `spider-wm/examples/custom_config.rs`.

pub mod builtin;
pub mod decoration;
pub mod graph;
pub mod groupbox;
pub mod misc;
pub mod spec;
pub mod sys;
pub mod tasklist;

use crate::color::Color;
use crate::draw::{measure_text, Align, Canvas, TextStyle};
use crate::popup::Popup;
use crate::state::WmState;
use crate::theme::Theme;
use std::time::{Duration, Instant};

pub use decoration::{Decorated, Decoration, PowerLineShape};
pub use graph::{Graph, GraphSource};
pub use groupbox::{GroupBox, GroupBoxStyle};
pub use misc::{AnalogueClock, AnimatedImage, Image, Separator, Spacer, Systray};
pub use spec::WidgetSpec;
pub use tasklist::TaskList;

/// Horizontal size requested by a widget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Fixed(f32),
    /// Shares the remaining space with the other stretch widgets.
    Stretch,
}

/// What a widget asks the window manager to do after a click.
#[derive(Clone)]
pub enum WidgetAction {
    /// Run a shell command.
    Spawn(String),
    /// Run a window manager command, e.g. `"next_layout"` or `"to_group 3"`.
    Command(String),
    /// Show a popup anchored to the widget.
    Popup(Box<Popup>),
}

impl std::fmt::Debug for WidgetAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WidgetAction::Spawn(s) => write!(f, "Spawn({s:?})"),
            WidgetAction::Command(s) => write!(f, "Command({s:?})"),
            WidgetAction::Popup(p) => write!(f, "Popup({:?})", p.name),
        }
    }
}

/// Context passed to widgets when measuring, drawing and clicking.
pub struct DrawCtx<'a> {
    pub theme: &'a Theme,
    pub state: &'a WmState,
    /// Bar height in pixels.
    pub height: f32,
}

/// A bar widget.
pub trait Widget {
    fn name(&self) -> &str;
    /// Requested width.
    fn length(&mut self, ctx: &DrawCtx) -> Length;
    /// Called on every WM state change and at least twice per second.
    /// Return `true` when the widget needs to be redrawn.
    fn poll(&mut self, state: &WmState) -> bool;
    /// Draws into `cv`, inside the horizontal span `[x, x + w)`.
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx);
    /// Mouse button press. `x` is relative to the widget. Buttons: 1 left,
    /// 2 middle, 3 right, 4/5 scroll up/down.
    fn click(&mut self, _button: u8, _x: f32, _ctx: &DrawCtx) -> Option<WidgetAction> {
        None
    }
    /// Animated widgets return how soon `poll` should run again (the bar is
    /// otherwise polled twice per second). Only the widget is redrawn.
    fn next_poll(&self) -> Option<Duration> {
        None
    }
}

/// Builds the action of a click, possibly from the current state.
pub enum ClickHandler {
    Fixed(WidgetAction),
    Dynamic(DynAction),
}

pub type DynAction = Box<dyn FnMut(&WmState) -> Option<WidgetAction>>;
type ColorFn = Box<dyn FnMut(&str) -> Option<Color>>;

type Source = Box<dyn FnMut(&WmState) -> String>;

/// A text widget. With a `source` it becomes any polling widget (clock, cpu…).
pub struct TextBox {
    name: String,
    text: String,
    pub fg: Option<Color>,
    pub font: Option<String>,
    pub size: Option<f32>,
    pub padding: Option<f32>,
    pub align: Align,
    pub stretch: bool,
    pub min_width: f32,
    pub max_width: Option<f32>,
    /// Format string, `{}` is replaced by the source output.
    pub format: Option<String>,
    interval: Option<Duration>,
    last: Option<Instant>,
    source: Option<Source>,
    color_fn: Option<ColorFn>,
    dyn_fg: Option<Color>,
    actions: Vec<(u8, ClickHandler)>,
}

impl TextBox {
    pub fn new(name: impl Into<String>) -> Self {
        TextBox {
            name: name.into(),
            text: String::new(),
            fg: None,
            font: None,
            size: None,
            padding: None,
            align: Align::Center,
            stretch: false,
            min_width: 0.0,
            max_width: None,
            format: None,
            interval: None,
            last: None,
            source: None,
            color_fn: None,
            dyn_fg: None,
            actions: Vec::new(),
        }
    }

    /// Static text.
    pub fn text(mut self, t: impl Into<String>) -> Self {
        self.text = t.into();
        self
    }

    /// Text computed by `f`. With `interval = None` it is recomputed on every
    /// poll (fine for cheap, state-derived text); otherwise at most once per
    /// interval.
    pub fn source(mut self, interval: Option<Duration>, f: impl FnMut(&WmState) -> String + 'static) -> Self {
        self.interval = interval;
        self.source = Some(Box::new(f));
        self
    }

    /// Colour chosen from the produced text (e.g. red when battery is low).
    pub fn color_by(mut self, f: impl FnMut(&str) -> Option<Color> + 'static) -> Self {
        self.color_fn = Some(Box::new(f));
        self
    }

    pub fn fg(mut self, c: Color) -> Self {
        self.fg = Some(c);
        self
    }
    pub fn font(mut self, f: impl Into<String>) -> Self {
        self.font = Some(f.into());
        self
    }
    pub fn size(mut self, s: f32) -> Self {
        self.size = Some(s);
        self
    }
    pub fn padding(mut self, p: f32) -> Self {
        self.padding = Some(p);
        self
    }
    pub fn align(mut self, a: Align) -> Self {
        self.align = a;
        self
    }
    pub fn stretch(mut self, s: bool) -> Self {
        self.stretch = s;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }
    pub fn max_width(mut self, w: f32) -> Self {
        self.max_width = Some(w);
        self
    }
    pub fn format(mut self, f: impl Into<String>) -> Self {
        self.format = Some(f.into());
        self
    }
    pub fn interval(mut self, d: Duration) -> Self {
        self.interval = Some(d);
        self
    }

    /// Fixed action for a mouse button.
    pub fn on_click(mut self, button: u8, action: WidgetAction) -> Self {
        self.actions.push((button, ClickHandler::Fixed(action)));
        self
    }

    /// Shortcut: run a WM command on left click.
    pub fn on_left(self, cmd: impl Into<String>) -> Self {
        self.on_click(1, WidgetAction::Command(cmd.into()))
    }

    /// Action computed at click time (e.g. a popup showing fresh data).
    pub fn on_click_with(mut self, button: u8, f: impl FnMut(&WmState) -> Option<WidgetAction> + 'static) -> Self {
        self.actions.push((button, ClickHandler::Dynamic(Box::new(f))));
        self
    }

    pub fn current_text(&self) -> String {
        match &self.format {
            Some(f) if !self.text.is_empty() => f.replace("{}", &self.text),
            _ => self.text.clone(),
        }
    }

    fn style(&self, theme: &Theme) -> TextStyle {
        TextStyle::new(
            self.font.clone().unwrap_or_else(|| theme.font.clone()),
            self.size.unwrap_or(theme.font_size),
            self.dyn_fg.or(self.fg).unwrap_or(theme.fg),
        )
    }
}

impl Widget for TextBox {
    fn name(&self) -> &str {
        &self.name
    }

    fn length(&mut self, ctx: &DrawCtx) -> Length {
        if self.stretch {
            return Length::Stretch;
        }
        let t = self.current_text();
        if t.is_empty() {
            return Length::Fixed(0.0);
        }
        let pad = self.padding.unwrap_or(ctx.theme.padding);
        let mut w = measure_text(&t, &self.style(ctx.theme)) + 2.0 * pad;
        w = w.max(self.min_width);
        if let Some(m) = self.max_width {
            w = w.min(m);
        }
        Length::Fixed(w.ceil())
    }

    fn poll(&mut self, state: &WmState) -> bool {
        let Some(src) = self.source.as_mut() else { return false };
        let due = match (self.interval, self.last) {
            (Some(iv), Some(l)) => l.elapsed() >= iv,
            _ => true,
        };
        if !due {
            return false;
        }
        self.last = Some(Instant::now());
        let t = src(state);
        if t != self.text {
            if let Some(cf) = self.color_fn.as_mut() {
                self.dyn_fg = cf(&t);
            }
            self.text = t;
            return true;
        }
        false
    }

    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        let t = self.current_text();
        if t.is_empty() {
            return;
        }
        let pad = self.padding.unwrap_or(ctx.theme.padding);
        let style = self.style(ctx.theme);
        cv.draw_text_in(&t, x + pad, (w - 2.0 * pad).max(0.0), ctx.height / 2.0, &style, self.align);
    }

    fn click(&mut self, button: u8, _x: f32, ctx: &DrawCtx) -> Option<WidgetAction> {
        // Force a refresh after any interaction (volume up, toggle…).
        self.last = None;
        for (b, h) in self.actions.iter_mut() {
            if *b == button {
                return match h {
                    ClickHandler::Fixed(a) => Some(a.clone()),
                    ClickHandler::Dynamic(f) => f(ctx.state),
                };
            }
        }
        None
    }
}
