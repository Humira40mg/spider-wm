//! Popup toolkit.
//!
//! Build a [`Popup`] declaratively, then show it either through the window
//! manager (`spiderctl`, widget clicks, key bindings) or from any program with
//! [`run_standalone`]:
//!
//! ```no_run
//! use spider_extra::popup::{Popup, run_standalone};
//! let p = Popup::new("hello")
//!     .width(320)
//!     .title("Hello from Spider")
//!     .text("Popups are plain Rust values: text, buttons, sliders, images…")
//!     .progress(0.6)
//!     .buttons(&[("ok", "OK"), ("cancel", "Cancel")]);
//! let events = run_standalone(p).unwrap();
//! println!("{events:?}");
//! ```
//!
//! Two ways to lay items out:
//! - **stacked**: `title`, `text`, `button`, `slider`… are placed one below
//!   the other;
//! - **relative** (qtile-extras' `PopupRelativeLayout`): set `width` and
//!   `height`, then [`Popup::place`] items with fractions of the popup size.
//!
//! Items can be named ([`Popup::named`]) and changed while the popup is open
//! from Rust callbacks ([`Popup::on_click`], [`Popup::on_change`]) through a
//! [`PopupCtl`]. [`Popup::refresh_every`] rebuilds the content periodically,
//! [`Popup::hide_on_mouse_leave`] closes it when the pointer leaves.

use crate::color::Color;
use crate::draw::{wrap_text, Align, Canvas, TextStyle};
use crate::geom::Rect;
use crate::theme::Theme;
use crate::x::{put_canvas, shape_from_alpha};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, EventMask, GrabMode, NotifyDetail, NotifyMode,
    StackMode, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub type CustomDraw = Arc<dyn Fn(&mut Canvas, f32, f32, f32, f32)>;
/// Button callback.
pub type ClickCallback = Rc<dyn Fn(&mut PopupCtl)>;
/// Slider callback, value in `0..=1`.
pub type SlideCallback = Rc<dyn Fn(&mut PopupCtl, f32)>;
/// Rebuilds a popup (see [`Popup::refresh_every`]).
pub type PopupBuilder = Rc<dyn Fn() -> Popup>;

pub fn expand_home(p: &str) -> String {
    match (p.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(h)) => format!("{h}/{rest}"),
        _ => p.to_string(),
    }
}

#[derive(Clone)]
pub enum ItemKind {
    /// Text, vertically centred in its box. `wrap` breaks lines to the width.
    Text { text: String, style: TextStyle, align: Align, wrap: bool },
    Rect { fill: Color, radius: f32 },
    Progress { value: f32, fg: Color, bg: Color },
    /// Draggable slider. `fg` is the filled part, `bg` the rest.
    Slider { id: String, value: f32, fg: Color, bg: Color, knob: Option<Color>, vertical: bool, on_change: Option<SlideCallback> },
    Button { id: String, label: String, style: TextStyle, bg: Color, hover: Color, radius: f32, on_click: Option<ClickCallback> },
    Image { img: Arc<Pixmap> },
    /// Free drawing: `f(canvas, x, y, w, h)`.
    Custom(CustomDraw),
}

impl ItemKind {
    pub fn text(text: &str, style: TextStyle, align: Align) -> Self {
        ItemKind::Text { text: text.into(), style, align, wrap: false }
    }
    pub fn wrapped_text(text: &str, style: TextStyle, align: Align) -> Self {
        ItemKind::Text { text: text.into(), style, align, wrap: true }
    }
    pub fn rect(fill: Color, radius: f32) -> Self {
        ItemKind::Rect { fill, radius }
    }
    pub fn button(label: &str, style: TextStyle, bg: Color, hover: Color, radius: f32) -> Self {
        ItemKind::Button { id: String::new(), label: label.into(), style, bg, hover, radius, on_click: None }
    }
    /// Horizontal slider, value in `0..=1`.
    pub fn slider(value: f32, fg: Color, bg: Color) -> Self {
        ItemKind::Slider { id: String::new(), value: value.clamp(0.0, 1.0), fg, bg, knob: None, vertical: false, on_change: None }
    }
    /// Vertical slider (bottom = 0, top = 1).
    pub fn vslider(value: f32, fg: Color, bg: Color) -> Self {
        ItemKind::Slider { id: String::new(), value: value.clamp(0.0, 1.0), fg, bg, knob: None, vertical: true, on_change: None }
    }
    pub fn progress(value: f32, fg: Color, bg: Color) -> Self {
        ItemKind::Progress { value: value.clamp(0.0, 1.0), fg, bg }
    }
    pub fn image(img: Arc<Pixmap>) -> Self {
        ItemKind::Image { img }
    }
}

/// A positioned popup element. `w < 0` means "full inner width".
#[derive(Clone)]
pub struct Item {
    /// Name used by [`PopupCtl`] to change the item while the popup is open.
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: ItemKind,
}

impl Item {
    pub fn new(x: f32, y: f32, w: f32, h: f32, kind: ItemKind) -> Self {
        Item { name: String::new(), x, y, w, h, kind }
    }
    pub fn named(mut self, name: &str) -> Self {
        self.name = name.into();
        self
    }
    fn interactive(&self) -> bool {
        matches!(self.kind, ItemKind::Button { .. } | ItemKind::Slider { .. })
    }
}

/// Where a popup appears on its screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PopupPos {
    /// Below/above the widget that opened it, else centred.
    #[default]
    Auto,
    Center,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// Absolute position.
    At(i32, i32),
    /// At the mouse pointer.
    Pointer,
}

impl std::str::FromStr for PopupPos {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "auto" => PopupPos::Auto,
            "center" | "centre" => PopupPos::Center,
            "top" => PopupPos::Top,
            "bottom" => PopupPos::Bottom,
            "top_left" => PopupPos::TopLeft,
            "top_right" => PopupPos::TopRight,
            "bottom_left" => PopupPos::BottomLeft,
            "bottom_right" => PopupPos::BottomRight,
            "pointer" | "mouse" => PopupPos::Pointer,
            _ => {
                let (x, y) = s.split_once(',').ok_or_else(|| format!("bad popup position `{s}`"))?;
                PopupPos::At(x.trim().parse().map_err(|_| "bad x")?, y.trim().parse().map_err(|_| "bad y")?)
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PopupEvent {
    /// A button was activated. `command` is set when the popup was built
    /// with `.commands(true)`: the window manager runs it.
    Clicked { popup: String, id: String, command: Option<String> },
    Slider { popup: String, id: String, value: f32, command: Option<String> },
    /// A callback asked the window manager to run a command.
    Command { popup: String, command: String },
    Closed { popup: String },
}

/// What a callback can do on the open popup (qtile-extras' `update_controls`).
pub struct PopupCtl<'a> {
    popup: &'a str,
    items: &'a mut Vec<Item>,
    events: Vec<PopupEvent>,
    close: bool,
    refresh: Option<Duration>,
}

impl PopupCtl<'_> {
    /// Changes the text of a named text or button.
    pub fn set_text(&mut self, name: &str, text: &str) {
        for it in self.items.iter_mut().filter(|i| i.name == name) {
            match &mut it.kind {
                ItemKind::Text { text: t, .. } => *t = text.into(),
                ItemKind::Button { label, .. } => *label = text.into(),
                _ => {}
            }
        }
    }
    /// Changes the value (`0..=1`) of a named slider or progress bar.
    pub fn set_value(&mut self, name: &str, v: f32) {
        for it in self.items.iter_mut().filter(|i| i.name == name) {
            match &mut it.kind {
                ItemKind::Slider { value, .. } | ItemKind::Progress { value, .. } => *value = v.clamp(0.0, 1.0),
                _ => {}
            }
        }
    }
    /// Changes the colour of a named rectangle, text or button label.
    pub fn set_color(&mut self, name: &str, c: Color) {
        for it in self.items.iter_mut().filter(|i| i.name == name) {
            match &mut it.kind {
                ItemKind::Rect { fill, .. } => *fill = c,
                ItemKind::Text { style, .. } | ItemKind::Button { style, .. } => style.color = c,
                _ => {}
            }
        }
    }
    /// Runs a window manager command (`spawn …`, `next_layout`…).
    pub fn command(&mut self, cmd: &str) {
        self.events.push(PopupEvent::Command { popup: self.popup.to_string(), command: cmd.to_string() });
    }
    /// Runs a shell command in the background.
    pub fn spawn(&mut self, cmd: &str) {
        spawn_detached(cmd);
    }
    /// Rebuilds the popup (fresh data) after `d` — needs `refresh_every`.
    pub fn refresh_in(&mut self, d: Duration) {
        self.refresh = Some(d);
    }
    pub fn close(&mut self) {
        self.close = true;
    }
}

/// Runs `sh -c cmd` without waiting for it.
pub fn spawn_detached(cmd: &str) {
    use std::os::unix::process::CommandExt;
    if let Ok(mut child) = std::process::Command::new("sh").arg("-c").arg(cmd).stdin(std::process::Stdio::null()).process_group(0).spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

#[derive(Default)]
struct Outcome {
    events: Vec<PopupEvent>,
    close: bool,
    redraw: bool,
    refresh: Option<Duration>,
}

/// A declarative popup window.
#[derive(Clone)]
pub struct Popup {
    pub name: String,
    pub theme: Theme,
    pub width: u32,
    pub height: Option<u32>,
    pub pos: PopupPos,
    pub bg: Option<Color>,
    pub border_width: f32,
    pub border_color: Option<Color>,
    pub radius: f32,
    pub timeout: Option<Duration>,
    /// Close after a click on a button (or anywhere when there is none).
    pub close_on_click: bool,
    /// Grab the keyboard: arrows/Tab to move, Enter to activate, Esc to close.
    pub keyboard: bool,
    /// Treat item ids as window manager commands.
    pub commands: bool,
    /// Close this long after the pointer leaves the popup.
    pub hide_on_mouse_leave: Option<Duration>,
    /// Rebuild the content periodically (see `refresh_every`).
    pub refresh: Option<(Duration, PopupBuilder)>,
    pub padding: f32,
    pub spacing: f32,
    pub items: Vec<Item>,
    cursor: f32,
    hover: Option<usize>,
    selected: Option<usize>,
    drag: Option<usize>,
}

impl Popup {
    pub fn new(name: impl Into<String>) -> Self {
        let theme = crate::theme::current();
        Popup {
            name: name.into(),
            theme,
            width: 300,
            height: None,
            pos: PopupPos::Auto,
            bg: None,
            border_width: 2.0,
            border_color: None,
            radius: 12.0,
            timeout: None,
            close_on_click: true,
            keyboard: false,
            commands: false,
            hide_on_mouse_leave: None,
            refresh: None,
            padding: 14.0,
            spacing: 8.0,
            items: Vec::new(),
            cursor: 14.0,
            hover: None,
            selected: None,
            drag: None,
        }
    }

    // ---- appearance & behaviour -------------------------------------------

    pub fn theme(mut self, t: Theme) -> Self {
        self.theme = t;
        self
    }
    /// Set the width before adding text (wrapping depends on it).
    pub fn width(mut self, w: u32) -> Self {
        self.width = w;
        self
    }
    pub fn height(mut self, h: u32) -> Self {
        self.height = Some(h);
        self
    }
    pub fn pos(mut self, p: PopupPos) -> Self {
        self.pos = p;
        self
    }
    pub fn bg(mut self, c: Color) -> Self {
        self.bg = Some(c);
        self
    }
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    pub fn border(mut self, w: f32, c: Color) -> Self {
        self.border_width = w;
        self.border_color = Some(c);
        self
    }
    pub fn no_border(mut self) -> Self {
        self.border_width = 0.0;
        self
    }
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = Some(d);
        self
    }
    pub fn close_on_click(mut self, b: bool) -> Self {
        self.close_on_click = b;
        self
    }
    pub fn keyboard(mut self, b: bool) -> Self {
        self.keyboard = b;
        self
    }
    pub fn commands(mut self, b: bool) -> Self {
        self.commands = b;
        self
    }
    /// qtile-extras' `hide_on_mouse_leave` + `hide_interval`.
    pub fn hide_on_mouse_leave(mut self, delay: Duration) -> Self {
        self.hide_on_mouse_leave = Some(delay);
        self
    }
    /// Rebuilds the items every `every` with `build` (live data: player,
    /// volume…). Hover and slider drags are kept.
    pub fn refresh_every(mut self, every: Duration, build: impl Fn() -> Popup + 'static) -> Self {
        self.refresh = Some((every, Rc::new(build)));
        self
    }
    pub fn padding(mut self, p: f32) -> Self {
        self.cursor += p - self.padding;
        self.padding = p;
        self
    }
    pub fn spacing(mut self, s: f32) -> Self {
        self.spacing = s;
        self
    }

    // ---- modifiers of the last added item ---------------------------------

    /// Names the last item (for [`PopupCtl`]).
    pub fn named(mut self, name: &str) -> Self {
        if let Some(it) = self.items.last_mut() {
            it.name = name.into();
        }
        self
    }
    /// Rust callback for the last button.
    pub fn on_click(mut self, f: impl Fn(&mut PopupCtl) + 'static) -> Self {
        if let Some(ItemKind::Button { on_click, .. }) = self.items.last_mut().map(|i| &mut i.kind) {
            *on_click = Some(Rc::new(f));
        }
        self
    }
    /// Rust callback for the last slider (value in `0..=1`).
    pub fn on_change(mut self, f: impl Fn(&mut PopupCtl, f32) + 'static) -> Self {
        if let Some(ItemKind::Slider { on_change, .. }) = self.items.last_mut().map(|i| &mut i.kind) {
            *on_change = Some(Rc::new(f));
        }
        self
    }

    // ---- content (stacked) ------------------------------------------------

    fn inner_w(&self) -> f32 {
        self.width as f32 - 2.0 * self.padding
    }

    fn push(mut self, h: f32, kind: ItemKind) -> Self {
        self.items.push(Item::new(self.padding, self.cursor, -1.0, h, kind));
        self.cursor += h + self.spacing;
        self
    }

    /// Adds an absolutely positioned item (does not move the stack cursor).
    pub fn item(mut self, it: Item) -> Self {
        self.items.push(it);
        self
    }

    /// Places an item with coordinates relative to the popup size (`0..=1`),
    /// like qtile-extras' `PopupRelativeLayout`. Set `width` and `height`
    /// first.
    pub fn place(self, x: f32, y: f32, w: f32, h: f32, kind: ItemKind) -> Self {
        let (pw, ph) = (self.width as f32, self.height.unwrap_or(self.width) as f32);
        self.item(Item::new(x * pw, y * ph, w * pw, h * ph, kind))
    }

    pub fn title(self, t: &str) -> Self {
        let style = TextStyle::new(format!("{}:bold", self.theme.font), self.theme.font_size * 1.25, self.theme.fg);
        self.text_styled(t, style, Align::Left)
    }

    /// Wrapped body text.
    pub fn text(self, t: &str) -> Self {
        let style = self.theme.text();
        self.text_styled(t, style, Align::Left)
    }

    pub fn text_styled(self, t: &str, style: TextStyle, align: Align) -> Self {
        let lines = wrap_text(t, &style, self.inner_w());
        let h = lines.len() as f32 * style.size * 1.4;
        self.push(h, ItemKind::Text { text: lines.join("\n"), style, align, wrap: false })
    }

    pub fn button(self, id: &str, label: &str) -> Self {
        self.buttons(&[(id, label)])
    }

    /// A row of equally sized buttons.
    pub fn buttons(mut self, buttons: &[(&str, &str)]) -> Self {
        let h = self.theme.font_size * 2.3;
        let n = buttons.len().max(1) as f32;
        let gap = 8.0;
        let bw = (self.inner_w() - gap * (n - 1.0)) / n;
        for (i, (id, label)) in buttons.iter().enumerate() {
            let kind = self.button_kind(id, label);
            self.items.push(Item::new(self.padding + i as f32 * (bw + gap), self.cursor, bw, h, kind));
        }
        self.cursor += h + self.spacing;
        self
    }

    fn button_kind(&self, id: &str, label: &str) -> ItemKind {
        ItemKind::Button {
            id: id.into(),
            label: label.into(),
            style: self.theme.text(),
            bg: self.theme.dim.with_alpha(90),
            hover: self.theme.accent.with_alpha(140),
            radius: 8.0,
            on_click: None,
        }
    }

    /// Menu row (left aligned, full width, flat).
    pub fn menu_entry(mut self, id: &str, label: &str) -> Self {
        let h = self.theme.font_size * 2.1;
        let kind = ItemKind::Button {
            id: id.into(),
            label: label.into(),
            style: self.theme.text(),
            bg: Color::TRANSPARENT,
            hover: self.theme.accent.with_alpha(110),
            radius: 6.0,
            on_click: None,
        };
        self.items.push(Item::new(self.padding, self.cursor, -1.0, h, kind));
        self.cursor += h + 2.0;
        self
    }

    pub fn progress(self, value: f32) -> Self {
        let (fg, bg) = (self.theme.accent, self.theme.dim.with_alpha(90));
        self.push(10.0, ItemKind::progress(value, fg, bg))
    }

    /// Draggable slider. With `.commands(true)`, `{}` in the id is replaced by
    /// the value in percent and run as a WM command.
    pub fn slider(self, id: &str, value: f32) -> Self {
        let (fg, bg) = (self.theme.accent, self.theme.dim.with_alpha(90));
        let mut kind = ItemKind::slider(value, fg, bg);
        if let ItemKind::Slider { id: i, .. } = &mut kind {
            *i = id.into();
        }
        self.push(22.0, kind)
    }

    /// Image (PNG, JPEG, WebP, SVG…) of the given height, full width.
    pub fn image(self, path: &str, height: f32) -> Self {
        let w = self.inner_w().max(1.0) as u32;
        match crate::images::load(std::path::Path::new(&expand_home(path)), w, height.max(1.0) as u32) {
            Some(img) => self.push(height, ItemKind::Image { img }),
            None => self,
        }
    }

    pub fn image_pixmap(self, img: Arc<Pixmap>, height: f32) -> Self {
        self.push(height, ItemKind::Image { img })
    }

    pub fn separator(self) -> Self {
        let c = self.theme.dim.with_alpha(120);
        self.push(1.0, ItemKind::Rect { fill: c, radius: 0.0 })
    }

    pub fn space(mut self, h: f32) -> Self {
        self.cursor += h;
        self
    }

    /// Custom drawn area of height `h`: `f(canvas, x, y, w, h)`.
    pub fn custom(self, h: f32, f: impl Fn(&mut Canvas, f32, f32, f32, f32) + 'static) -> Self {
        self.push(h, ItemKind::Custom(Arc::new(f)))
    }

    // ---- geometry & rendering --------------------------------------------

    pub fn size(&self) -> (u32, u32) {
        let h = self.height.unwrap_or((self.cursor - self.spacing + self.padding).ceil().max(20.0) as u32);
        (self.width, h)
    }

    fn rect_of(&self, it: &Item) -> (f32, f32, f32, f32) {
        let w = if it.w < 0.0 { self.inner_w() } else { it.w };
        (it.x, it.y, w, it.h)
    }

    /// (track start, track length, knob radius, thickness) of a slider.
    fn slider_geom(it_w: f32, it_h: f32, vertical: bool) -> (f32, f32, f32, f32) {
        if vertical {
            let knob = (it_w / 2.0 - 1.0).clamp(4.0, 9.0);
            (knob, (it_h - 2.0 * knob).max(1.0), knob, (it_w * 0.3).clamp(4.0, 10.0))
        } else {
            let knob = (it_h / 2.0 - 1.0).max(3.0);
            (knob, (it_w - 2.0 * knob).max(1.0), knob, 6.0)
        }
    }

    pub fn render(&self) -> Canvas {
        let (w, h) = self.size();
        let mut cv = Canvas::new(w, h);
        cv.clear(Color::TRANSPARENT);
        let bg = self.bg.unwrap_or(self.theme.bg);
        cv.fill_rounded_rect(0.0, 0.0, w as f32, h as f32, self.radius, bg);
        if self.border_width > 0.0 {
            let bc = self.border_color.unwrap_or(self.theme.accent);
            cv.stroke_rounded_rect(0.0, 0.0, w as f32, h as f32, self.radius, self.border_width, bc);
        }
        for (i, it) in self.items.iter().enumerate() {
            let (x, y, iw, ih) = self.rect_of(it);
            let active = self.hover == Some(i) || self.selected == Some(i) || self.drag == Some(i);
            match &it.kind {
                ItemKind::Text { text, style, align, wrap } => {
                    let lines = if *wrap { wrap_text(text, style, iw) } else { text.split('\n').map(String::from).collect() };
                    let lh = style.size * 1.4;
                    let top = y + (ih - lh * lines.len() as f32).max(0.0) / 2.0;
                    for (k, line) in lines.iter().enumerate() {
                        cv.draw_text_in(line, x, iw, top + lh * (k as f32 + 0.5), style, *align);
                    }
                }
                ItemKind::Rect { fill, radius } => cv.fill_rounded_rect(x, y, iw, ih, *radius, *fill),
                ItemKind::Progress { value, fg, bg } => {
                    cv.fill_rounded_rect(x, y, iw, ih, ih / 2.0, *bg);
                    if *value > 0.0 {
                        cv.fill_rounded_rect(x, y, (iw * value).max(ih), ih, ih / 2.0, *fg);
                    }
                }
                ItemKind::Slider { value, fg, bg, knob, vertical, .. } => {
                    let (start, len, kr, th) = Self::slider_geom(iw, ih, *vertical);
                    let kc = if active { self.theme.fg } else { knob.unwrap_or(*fg) };
                    if *vertical {
                        let (cx, top) = (x + iw / 2.0, y + start);
                        let vy = top + len * (1.0 - value);
                        cv.fill_rounded_rect(cx - th / 2.0, top, th, len, th / 2.0, *bg);
                        cv.fill_rounded_rect(cx - th / 2.0, vy, th, top + len - vy, th / 2.0, *fg);
                        cv.fill_circle(cx, vy, kr + if active { 1.0 } else { 0.0 }, kc);
                    } else {
                        let ty = y + (ih - th) / 2.0;
                        cv.fill_rounded_rect(x, ty, iw, th, th / 2.0, *bg);
                        cv.fill_rounded_rect(x, ty, start + len * value, th, th / 2.0, *fg);
                        cv.fill_circle(x + start + len * value, y + ih / 2.0, kr, kc);
                    }
                }
                ItemKind::Button { label, style, bg, hover, radius, .. } => {
                    let c = if active { *hover } else { *bg };
                    if c.a > 0 {
                        cv.fill_rounded_rect(x, y, iw, ih, *radius, c);
                    }
                    let align = if bg.a == 0 && hover.a > 0 && it.w < 0.0 { Align::Left } else { Align::Center };
                    let pad = if align == Align::Left { 10.0 } else { 0.0 };
                    cv.draw_text_in(label, x + pad, iw - 2.0 * pad, y + ih / 2.0, style, align);
                }
                ItemKind::Image { img } => cv.draw_image(img, x, y, iw, ih),
                ItemKind::Custom(f) => f(&mut cv, x, y, iw, ih),
            }
        }
        cv
    }

    // ---- interaction (pure, unit-testable) --------------------------------

    fn hit(&self, px: f32, py: f32) -> Option<usize> {
        self.items.iter().enumerate().rev().find_map(|(i, it)| {
            let (x, y, w, h) = self.rect_of(it);
            (it.interactive() && px >= x && px < x + w && py >= y && py < y + h).then_some(i)
        })
    }

    fn command_for(&self, id: &str, value: Option<f32>) -> Option<String> {
        if !self.commands || id.is_empty() {
            return None;
        }
        Some(match value {
            Some(v) => id.replace("{}", &format!("{}", (v * 100.0).round() as i32)),
            None => id.to_string(),
        })
    }

    /// Runs a callback with a [`PopupCtl`] and merges its effects.
    fn with_ctl(&mut self, o: &mut Outcome, f: impl FnOnce(&mut PopupCtl)) {
        let name = self.name.clone();
        let mut ctl = PopupCtl { popup: &name, items: &mut self.items, events: Vec::new(), close: false, refresh: None };
        f(&mut ctl);
        o.events.append(&mut ctl.events);
        o.close |= ctl.close;
        o.refresh = ctl.refresh.or(o.refresh);
        o.redraw = true;
    }

    fn activate(&mut self, i: usize) -> Outcome {
        let mut o = Outcome::default();
        if let ItemKind::Button { id, on_click, .. } = &self.items[i].kind {
            let (id, cb) = (id.clone(), on_click.clone());
            if !id.is_empty() || cb.is_none() {
                let command = self.command_for(&id, None);
                o.events.push(PopupEvent::Clicked { popup: self.name.clone(), id, command });
            }
            if let Some(cb) = cb {
                self.with_ctl(&mut o, |c| cb(c));
            }
            o.close |= self.close_on_click;
        }
        o
    }

    fn set_slider_value(&mut self, i: usize, v: f32) -> Outcome {
        let name = self.name.clone();
        let mut o = Outcome { redraw: true, ..Default::default() };
        let (id, cb) = match &mut self.items[i].kind {
            ItemKind::Slider { id, value, on_change, .. } => {
                if (*value - v).abs() < 0.005 {
                    return Outcome::default();
                }
                *value = v;
                (id.clone(), on_change.clone())
            }
            _ => return o,
        };
        if !id.is_empty() || cb.is_none() {
            let command = self.command_for(&id, Some(v));
            o.events.push(PopupEvent::Slider { popup: name, id, value: v, command });
        }
        if let Some(cb) = cb {
            self.with_ctl(&mut o, |c| cb(c, v));
        }
        o
    }

    fn set_slider(&mut self, i: usize, px: f32, py: f32) -> Outcome {
        let (x, y, w, h) = self.rect_of(&self.items[i]);
        let vertical = matches!(self.items[i].kind, ItemKind::Slider { vertical: true, .. });
        let (start, len, _, _) = Self::slider_geom(w, h, vertical);
        let v = if vertical { 1.0 - (py - y - start) / len } else { (px - x - start) / len };
        self.set_slider_value(i, v.clamp(0.0, 1.0))
    }

    fn on_press(&mut self, x: f32, y: f32, button: u8) -> Outcome {
        if button != 1 {
            return Outcome { close: button == 3 && self.close_on_click, ..Default::default() };
        }
        match self.hit(x, y) {
            Some(i) if matches!(self.items[i].kind, ItemKind::Slider { .. }) => {
                self.drag = Some(i);
                let mut o = self.set_slider(i, x, y);
                o.redraw = true;
                o
            }
            Some(i) => self.activate(i),
            None => Outcome { close: self.close_on_click && !self.items.iter().any(|i| i.interactive()), ..Default::default() },
        }
    }

    fn on_release(&mut self) -> Outcome {
        let had = self.drag.take().is_some();
        Outcome { redraw: had, ..Default::default() }
    }

    fn on_motion(&mut self, x: f32, y: f32) -> Outcome {
        if let Some(i) = self.drag {
            return self.set_slider(i, x, y);
        }
        let h = self.hit(x, y);
        if h != self.hover {
            self.hover = h;
            if h.is_some() {
                self.selected = None;
            }
            return Outcome { redraw: true, ..Default::default() };
        }
        Outcome::default()
    }

    fn on_leave(&mut self) -> Outcome {
        let r = self.hover.take().is_some();
        Outcome { redraw: r, ..Default::default() }
    }

    fn on_key(&mut self, keysym: u32) -> Outcome {
        const ESC: u32 = 0xff1b;
        const RET: u32 = 0xff0d;
        const KP_ENTER: u32 = 0xff8d;
        const UP: u32 = 0xff52;
        const DOWN: u32 = 0xff54;
        const LEFT: u32 = 0xff51;
        const RIGHT: u32 = 0xff53;
        const TAB: u32 = 0xff09;
        let inter: Vec<usize> = (0..self.items.len()).filter(|&i| self.items[i].interactive()).collect();
        let cur = self.selected.or(self.hover).and_then(|s| inter.iter().position(|&i| i == s));
        let mv = |d: isize| -> Option<usize> {
            if inter.is_empty() {
                return None;
            }
            let n = inter.len() as isize;
            let p = match cur {
                Some(c) => (c as isize + d).rem_euclid(n),
                None if d > 0 => 0,
                None => n - 1,
            };
            Some(inter[p as usize])
        };
        // Arrows along a slider's axis change its value.
        if let Some(i) = cur.map(|c| inter[c]) {
            if let ItemKind::Slider { value, vertical, .. } = self.items[i].kind {
                let delta = match (vertical, keysym) {
                    (false, RIGHT) | (true, UP) => Some(0.05),
                    (false, LEFT) | (true, DOWN) => Some(-0.05),
                    _ => None,
                };
                if let Some(d) = delta {
                    return self.set_slider_value(i, (value + d).clamp(0.0, 1.0));
                }
            }
        }
        match keysym {
            ESC | 0x71 /* q */ => Outcome { close: true, ..Default::default() },
            RET | KP_ENTER | 0x20 => match cur.map(|c| inter[c]) {
                Some(i) => self.activate(i),
                None => Outcome::default(),
            },
            UP | LEFT => {
                self.selected = mv(-1);
                self.hover = None;
                Outcome { redraw: true, ..Default::default() }
            }
            DOWN | RIGHT | TAB => {
                self.selected = mv(1);
                self.hover = None;
                Outcome { redraw: true, ..Default::default() }
            }
            _ => Outcome::default(),
        }
    }

    /// Replaces the items with a fresh build, keeping interaction state.
    fn rebuild(&mut self) {
        let Some((_, build)) = self.refresh.clone() else { return };
        let fresh = build();
        self.items = fresh.items;
        self.hover = self.hover.filter(|&i| i < self.items.len());
        self.selected = self.selected.filter(|&i| i < self.items.len());
    }
}

/// A keyboard/mouse driven menu; entry ids are window manager commands.
pub struct Menu {
    popup: Popup,
}

impl Menu {
    pub fn new(name: &str) -> Self {
        Menu { popup: Popup::new(name).width(260).keyboard(true).commands(true).padding(8.0).spacing(4.0).pos(PopupPos::Center) }
    }
    pub fn theme(mut self, t: Theme) -> Self {
        self.popup.theme = t;
        self
    }
    pub fn width(mut self, w: u32) -> Self {
        self.popup.width = w;
        self
    }
    pub fn title(mut self, t: &str) -> Self {
        self.popup = self.popup.title(t).separator();
        self
    }
    /// Adds an entry; `command` is a WM command such as `spawn firefox`.
    pub fn entry(mut self, label: &str, command: &str) -> Self {
        self.popup = self.popup.menu_entry(command, label);
        self
    }
    pub fn separator(mut self) -> Self {
        self.popup = self.popup.separator();
        self
    }
    pub fn pos(mut self, p: PopupPos) -> Self {
        self.popup.pos = p;
        self
    }
    pub fn build(mut self) -> Popup {
        self.popup.selected = self.popup.items.iter().position(|i| i.interactive());
        self.popup
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

/// Desktop notification bubble (stacked in the top-right corner).
#[derive(Clone, Debug)]
pub struct Notification {
    pub summary: String,
    pub body: String,
    pub timeout: Duration,
    pub urgency: Urgency,
    pub icon: Option<String>,
    pub actions: Vec<(String, String)>,
}

impl Notification {
    pub fn new(summary: &str) -> Self {
        Notification {
            summary: summary.into(),
            body: String::new(),
            timeout: Duration::from_secs(5),
            urgency: Urgency::Normal,
            icon: None,
            actions: Vec::new(),
        }
    }
    pub fn body(mut self, b: &str) -> Self {
        self.body = b.into();
        self
    }
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }
    pub fn urgency(mut self, u: Urgency) -> Self {
        self.urgency = u;
        self
    }
    pub fn icon(mut self, path: &str) -> Self {
        self.icon = Some(path.into());
        self
    }
    /// Adds a button; `command` is a WM command.
    pub fn action(mut self, command: &str, label: &str) -> Self {
        self.actions.push((command.into(), label.into()));
        self
    }

    pub fn to_popup(&self, theme: &Theme) -> Popup {
        let border = match self.urgency {
            Urgency::Critical => theme.urgent,
            Urgency::Low => theme.dim,
            Urgency::Normal => theme.accent,
        };
        let mut p = Popup::new(format!("notification-{}", self.summary))
            .theme(theme.clone())
            .width(340)
            .pos(PopupPos::TopRight)
            .border(2.0, border)
            .commands(true);
        if self.urgency != Urgency::Critical {
            p = p.timeout(self.timeout);
        }
        if let Some(i) = &self.icon {
            p = p.image(i, 48.0);
        }
        p = p.title(&self.summary);
        if !self.body.is_empty() {
            p = p.text(&self.body);
        }
        if !self.actions.is_empty() {
            let a: Vec<(&str, &str)> = self.actions.iter().map(|(c, l)| (c.as_str(), l.as_str())).collect();
            p = p.buttons(&a);
        }
        p
    }
}

// ---------------------------------------------------------------------------
// X11 side
// ---------------------------------------------------------------------------

struct Live {
    win: Window,
    gc: u32,
    popup: Popup,
    canvas: Canvas,
    rect: Rect,
    expires: Option<Instant>,
    close_at: Option<Instant>,
    next_refresh: Option<Instant>,
    notification: bool,
    area: Rect,
    grab_pending: bool,
}

/// Owns the popup windows. The window manager forwards X events to
/// [`PopupManager::handle_event`]; standalone programs use [`run_standalone`].
pub struct PopupManager {
    root: Window,
    depth: u8,
    live: Vec<Live>,
    keymap: Option<(u8, usize, Vec<u32>)>,
    grabbed: Option<Window>,
    pub theme: Theme,
}

pub type XResult<T> = Result<T, Box<dyn std::error::Error>>;

impl PopupManager {
    pub fn new(conn: &RustConnection, screen_num: usize) -> Self {
        let s = &conn.setup().roots[screen_num];
        PopupManager { root: s.root, depth: s.root_depth, live: Vec::new(), keymap: None, grabbed: None, theme: Theme::default() }
    }

    pub fn owns(&self, w: Window) -> bool {
        self.live.iter().any(|l| l.win == w)
    }

    pub fn is_open(&self, name: &str) -> bool {
        self.live.iter().any(|l| l.popup.name == name)
    }

    pub fn has_keyboard_grab(&self) -> bool {
        self.grabbed.is_some()
    }

    fn resolve(&self, conn: &RustConnection, p: &Popup, w: u32, h: u32, area: Rect, anchor: Option<Rect>) -> Rect {
        let m = 10;
        let (wi, hi) = (w as i32, h as i32);
        let r = |x, y| Rect::new(x, y, w, h);
        let rect = match p.pos {
            PopupPos::Auto => match anchor {
                Some(a) => {
                    let y = if a.y <= area.center().1 { a.bottom() + 6 } else { a.y - hi - 6 };
                    r(a.x + a.w as i32 / 2 - wi / 2, y)
                }
                None => area.centered(w, h),
            },
            PopupPos::Center => area.centered(w, h),
            PopupPos::Top => r(area.center().0 - wi / 2, area.y + m),
            PopupPos::Bottom => r(area.center().0 - wi / 2, area.bottom() - hi - m),
            PopupPos::TopLeft => r(area.x + m, area.y + m),
            PopupPos::TopRight => r(area.right() - wi - m, area.y + m),
            PopupPos::BottomLeft => r(area.x + m, area.bottom() - hi - m),
            PopupPos::BottomRight => r(area.right() - wi - m, area.bottom() - hi - m),
            PopupPos::At(x, y) => r(x, y),
            PopupPos::Pointer => match conn.query_pointer(self.root).ok().and_then(|c| c.reply().ok()) {
                Some(q) => r(q.root_x as i32, q.root_y as i32),
                None => area.centered(w, h),
            },
        };
        rect.clamp_into(&area)
    }

    /// Shows a popup on the screen area `area` (usually the usable area of
    /// the focused screen). `anchor` is the rect of the widget that opened it.
    /// A popup with the same name is replaced.
    pub fn show(&mut self, conn: &RustConnection, popup: Popup, area: Rect, anchor: Option<Rect>) -> XResult<Window> {
        let notification = popup.name.starts_with("notification-");
        if let Some(l) = self.live.iter().find(|l| l.popup.name == popup.name) {
            let w = l.win;
            self.close(conn, w)?;
        }
        let (w, h) = popup.size();
        let mut rect = self.resolve(conn, &popup, w, h, area, anchor);
        if notification {
            let below: i32 = self
                .live
                .iter()
                .filter(|l| l.notification && l.area == area)
                .map(|l| l.rect.h as i32 + 8)
                .sum();
            rect.y += below;
        }
        let win = conn.generate_id()?;
        let bg = popup.bg.unwrap_or(popup.theme.bg);
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(bg.pixel())
            .border_pixel(0)
            .event_mask(
                EventMask::EXPOSURE
                    | EventMask::BUTTON_PRESS
                    | EventMask::BUTTON_RELEASE
                    | EventMask::POINTER_MOTION
                    | EventMask::ENTER_WINDOW
                    | EventMask::LEAVE_WINDOW
                    | EventMask::KEY_PRESS,
            );
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            self.root,
            rect.x as i16,
            rect.y as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &aux,
        )?;
        conn.change_property8(
            x11rb::protocol::xproto::PropMode::REPLACE,
            win,
            x11rb::protocol::xproto::AtomEnum::WM_CLASS,
            x11rb::protocol::xproto::AtomEnum::STRING,
            b"spider-popup\0spider-popup\0",
        )?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, win, &CreateGCAux::new())?;
        let canvas = popup.render();
        if popup.radius > 0.0 {
            shape_from_alpha(conn, win, &canvas)?;
        }
        conn.map_window(win)?;
        conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        let expires = popup.timeout.map(|t| Instant::now() + t);
        let next_refresh = popup.refresh.as_ref().map(|(d, _)| Instant::now() + *d);
        let grab_pending = popup.keyboard;
        self.live.push(Live { win, gc, popup, canvas, rect, expires, close_at: None, next_refresh, notification, area, grab_pending });
        conn.flush()?;
        Ok(win)
    }

    /// Shows the popup, or closes it if one with the same name is open.
    pub fn toggle(&mut self, conn: &RustConnection, popup: Popup, area: Rect, anchor: Option<Rect>) -> XResult<bool> {
        if let Some(w) = self.live.iter().find(|l| l.popup.name == popup.name).map(|l| l.win) {
            self.close(conn, w)?;
            return Ok(false);
        }
        self.show(conn, popup, area, anchor)?;
        Ok(true)
    }

    pub fn notify(&mut self, conn: &RustConnection, n: &Notification, area: Rect) -> XResult<Window> {
        let p = n.to_popup(&self.theme);
        self.show(conn, p, area, None)
    }

    pub fn close(&mut self, conn: &RustConnection, win: Window) -> XResult<Option<PopupEvent>> {
        let Some(i) = self.live.iter().position(|l| l.win == win) else { return Ok(None) };
        let l = self.live.remove(i);
        if self.grabbed == Some(win) {
            conn.ungrab_keyboard(x11rb::CURRENT_TIME)?;
            self.grabbed = None;
        }
        conn.free_gc(l.gc)?;
        conn.destroy_window(win)?;
        if l.notification {
            self.restack(conn, l.area)?;
        }
        conn.flush()?;
        Ok(Some(PopupEvent::Closed { popup: l.popup.name }))
    }

    pub fn close_named(&mut self, conn: &RustConnection, name: &str) -> XResult<()> {
        while let Some(w) = self.live.iter().find(|l| l.popup.name == name).map(|l| l.win) {
            self.close(conn, w)?;
        }
        Ok(())
    }

    pub fn close_all(&mut self, conn: &RustConnection) -> XResult<()> {
        while let Some(w) = self.live.first().map(|l| l.win) {
            self.close(conn, w)?;
        }
        Ok(())
    }

    fn restack(&mut self, conn: &RustConnection, area: Rect) -> XResult<()> {
        let mut y = None;
        for l in self.live.iter_mut().filter(|l| l.notification && l.area == area) {
            let base = *y.get_or_insert(l.rect.y.min(area.y + 10));
            l.rect.y = base;
            conn.configure_window(l.win, &ConfigureWindowAux::new().y(base))?;
            y = Some(base + l.rect.h as i32 + 8);
        }
        Ok(())
    }

    fn redraw(&mut self, conn: &RustConnection, idx: usize) -> XResult<()> {
        let l = &mut self.live[idx];
        l.canvas = l.popup.render();
        put_canvas(conn, l.win, l.gc, self.depth, &l.canvas, 0, 0)?;
        Ok(())
    }

    fn keysym(&mut self, conn: &RustConnection, code: u8) -> u32 {
        if self.keymap.is_none() {
            let s = conn.setup();
            let (min, max) = (s.min_keycode, s.max_keycode);
            if let Ok(Ok(r)) = conn.get_keyboard_mapping(min, max - min + 1).map(|c| c.reply()) {
                self.keymap = Some((min, r.keysyms_per_keycode as usize, r.keysyms));
            }
        }
        match &self.keymap {
            Some((min, per, syms)) if code >= *min => syms.get((code - min) as usize * per).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn apply(&mut self, conn: &RustConnection, idx: usize, o: Outcome) -> XResult<Vec<PopupEvent>> {
        let mut events = o.events;
        let win = self.live[idx].win;
        if let Some(d) = o.refresh {
            self.live[idx].next_refresh = Some(Instant::now() + d);
        }
        if o.close {
            if let Some(e) = self.close(conn, win)? {
                events.push(e);
            }
        } else if o.redraw {
            self.redraw(conn, idx)?;
            conn.flush()?;
        }
        Ok(events)
    }

    /// Handles an X event. Returns `None` when the event is not for a popup.
    pub fn handle_event(&mut self, conn: &RustConnection, ev: &Event) -> Option<Vec<PopupEvent>> {
        let target = match ev {
            Event::Expose(e) => e.window,
            Event::ButtonPress(e) => e.event,
            Event::ButtonRelease(e) => e.event,
            Event::MotionNotify(e) => e.event,
            Event::EnterNotify(e) => e.event,
            Event::LeaveNotify(e) => e.event,
            Event::KeyPress(e) => e.event,
            _ => return None,
        };
        let idx = self.live.iter().position(|l| l.win == target)?;
        let r: XResult<Vec<PopupEvent>> = (|| {
            match ev {
                Event::Expose(e) => {
                    if e.count == 0 {
                        let l = &mut self.live[idx];
                        put_canvas(conn, l.win, l.gc, self.depth, &l.canvas, 0, 0)?;
                        if l.grab_pending {
                            l.grab_pending = false;
                            let g = conn
                                .grab_keyboard(false, l.win, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?
                                .reply()?;
                            if g.status == x11rb::protocol::xproto::GrabStatus::SUCCESS {
                                self.grabbed = Some(l.win);
                            }
                        }
                        conn.flush()?;
                    }
                    Ok(vec![])
                }
                Event::ButtonPress(e) => {
                    let o = self.live[idx].popup.on_press(e.event_x as f32, e.event_y as f32, e.detail);
                    self.apply(conn, idx, o)
                }
                Event::ButtonRelease(_) => {
                    let o = self.live[idx].popup.on_release();
                    self.apply(conn, idx, o)
                }
                Event::MotionNotify(e) => {
                    let o = self.live[idx].popup.on_motion(e.event_x as f32, e.event_y as f32);
                    self.apply(conn, idx, o)
                }
                Event::EnterNotify(_) => {
                    self.live[idx].close_at = None;
                    Ok(vec![])
                }
                Event::LeaveNotify(e) => {
                    let l = &mut self.live[idx];
                    if e.mode == NotifyMode::NORMAL && e.detail != NotifyDetail::INFERIOR && l.popup.drag.is_none() {
                        if let Some(d) = l.popup.hide_on_mouse_leave {
                            l.close_at = Some(Instant::now() + d);
                        }
                    }
                    let o = self.live[idx].popup.on_leave();
                    self.apply(conn, idx, o)
                }
                Event::KeyPress(e) => {
                    let ks = self.keysym(conn, e.detail);
                    let o = self.live[idx].popup.on_key(ks);
                    self.apply(conn, idx, o)
                }
                _ => Ok(vec![]),
            }
        })();
        Some(r.unwrap_or_default())
    }

    /// Closes expired popups and rebuilds the ones due for a refresh.
    pub fn tick(&mut self, conn: &RustConnection) -> Vec<PopupEvent> {
        let now = Instant::now();
        let expired: Vec<Window> = self
            .live
            .iter()
            .filter(|l| l.expires.is_some_and(|e| e <= now) || l.close_at.is_some_and(|e| e <= now))
            .map(|l| l.win)
            .collect();
        let events = expired.into_iter().filter_map(|w| self.close(conn, w).ok().flatten()).collect();
        for i in 0..self.live.len() {
            let l = &mut self.live[i];
            if l.popup.drag.is_none() && l.next_refresh.is_some_and(|t| t <= now) {
                l.popup.rebuild();
                l.next_refresh = l.popup.refresh.as_ref().map(|(d, _)| now + *d);
                let _ = self.redraw(conn, i);
            }
        }
        let _ = conn.flush();
        events
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.live.iter().flat_map(|l| [l.expires, l.close_at, l.next_refresh]).flatten().min()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Puts every popup back on top of the stacking order.
    pub fn raise_all(&self, conn: &RustConnection) -> XResult<()> {
        for l in &self.live {
            conn.configure_window(l.win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        }
        Ok(())
    }
}

/// Waits until `fd` is readable or `timeout_ms` elapses (-1 = forever).
pub fn wait_readable(fd: i32, timeout_ms: i32) {
    let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    unsafe {
        libc::poll(&mut p, 1, timeout_ms);
    }
}

/// Shows a popup from any program (no window manager integration needed)
/// and blocks until it is closed. Returns every event it produced.
pub fn run_standalone(popup: Popup) -> XResult<Vec<PopupEvent>> {
    use std::os::unix::io::AsRawFd;
    let (conn, screen) = RustConnection::connect(None)?;
    let mut mgr = PopupManager::new(&conn, screen);
    let s = &conn.setup().roots[screen];
    let area = Rect::new(0, 0, s.width_in_pixels as u32, s.height_in_pixels as u32);
    mgr.show(&conn, popup, area, None)?;
    let fd = conn.stream().as_raw_fd();
    let mut out = Vec::new();
    while !mgr.is_empty() {
        while let Some(ev) = conn.poll_for_event()? {
            if let Some(evs) = mgr.handle_event(&conn, &ev) {
                out.extend(evs);
            }
        }
        out.extend(mgr.tick(&conn));
        if mgr.is_empty() {
            break;
        }
        let timeout = mgr
            .next_deadline()
            .map(|d| d.saturating_duration_since(Instant::now()).as_millis() as i32 + 1)
            .unwrap_or(-1);
        conn.flush()?;
        wait_readable(fd, timeout);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn stacking_and_size() {
        let p = Popup::new("t").width(200).title("Hi").button("a", "A").progress(0.5);
        let (w, h) = p.size();
        assert_eq!(w, 200);
        assert!(h > 60);
        let cv = p.render();
        assert_eq!(cv.width(), 200);
    }

    #[test]
    fn button_click_and_keyboard() {
        let mut p = Popup::new("m").commands(true).button("spawn xterm", "Term").button("quit", "Quit");
        let it = p.items[0].clone();
        let o = p.on_press(it.x + 5.0, it.y + 5.0, 1);
        assert_eq!(
            o.events,
            vec![PopupEvent::Clicked { popup: "m".into(), id: "spawn xterm".into(), command: Some("spawn xterm".into()) }]
        );
        assert!(o.close);
        p.on_key(0xff54); // down -> first
        p.on_key(0xff54); // down -> second
        let o = p.on_key(0xff0d);
        assert!(matches!(&o.events[0], PopupEvent::Clicked { id, .. } if id == "quit"));
        assert!(p.on_key(0xff1b).close);
    }

    #[test]
    fn slider_command() {
        let mut p = Popup::new("v").commands(true).slider("spawn vol {}%", 0.2);
        let it = p.items[0].clone();
        let w = p.inner_w();
        let o = p.on_press(it.x + w - 1.0, it.y + 5.0, 1);
        assert!(matches!(&o.events[0], PopupEvent::Slider { command: Some(c), .. } if c == "spawn vol 100%"));
    }

    #[test]
    fn vertical_slider_callbacks_and_live_updates() {
        let th = Theme::default();
        let style = th.text();
        let seen = Rc::new(Cell::new(-1.0f32));
        let s2 = seen.clone();
        let mut p = Popup::new("home")
            .width(100)
            .height(200)
            .close_on_click(false)
            .place(0.0, 0.0, 1.0, 0.1, ItemKind::text("50%", style.clone(), Align::Center))
            .named("pct")
            .place(0.3, 0.1, 0.4, 0.8, ItemKind::vslider(0.5, th.accent, th.dim))
            .named("vol")
            .on_change(move |ctl, v| {
                s2.set(v);
                ctl.set_text("pct", &format!("{}%", (v * 100.0).round()));
            })
            .place(0.0, 0.9, 1.0, 0.1, ItemKind::button("mute", style, th.dim, th.accent, 4.0))
            .on_click(|ctl| {
                ctl.set_value("vol", 0.0);
                ctl.set_text("pct", "0%");
                ctl.command("spawn mute");
            });
        // Click near the top of the vertical slider → value close to 1.
        let o = p.on_press(50.0, 30.0, 1);
        assert!(seen.get() > 0.9, "{}", seen.get());
        assert!(o.redraw && !o.close);
        assert!(matches!(&p.items[0].kind, ItemKind::Text { text, .. } if text == "100%" || text == "99%" || text == "98%" || text == "97%" || text == "96%"));
        p.on_release();
        // Button callback updates other items and asks the WM to run a command.
        let o = p.on_press(50.0, 190.0, 1);
        assert!(matches!(&o.events[0], PopupEvent::Command { command, .. } if command == "spawn mute"));
        assert!(matches!(&p.items[1].kind, ItemKind::Slider { value, .. } if *value == 0.0));
        assert!(matches!(&p.items[0].kind, ItemKind::Text { text, .. } if text == "0%"));
    }

    #[test]
    fn refresh_rebuilds_items() {
        let n = Rc::new(Cell::new(0));
        let n2 = n.clone();
        let mut p = Popup::new("r").text("a").refresh_every(Duration::from_secs(1), move || {
            n2.set(n2.get() + 1);
            Popup::new("r").text("b").text("c")
        });
        p.rebuild();
        assert_eq!(n.get(), 1);
        assert_eq!(p.items.len(), 2);
    }

    #[test]
    fn positions() {
        assert_eq!("top_right".parse::<PopupPos>().unwrap(), PopupPos::TopRight);
        assert_eq!("10, 20".parse::<PopupPos>().unwrap(), PopupPos::At(10, 20));
    }
}
