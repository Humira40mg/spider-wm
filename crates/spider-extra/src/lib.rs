//! # Spider Extra
//!
//! The drawing, widget and popup toolkit used by **Spider Window Manager**.
//! It plays the same role as `qtile-extras` does for Qtile, but it is also the
//! place where the bar and every built-in widget live, so that writing your own
//! widget uses exactly the same API as the built-in ones.
//!
//! * [`draw`]: a small software canvas (tiny-skia) with text rendering (ttf-parser + tiny-skia, glyph cache).
//! * [`widget`]: the [`widget::Widget`] trait, built-in widgets and decorations.
//! * [`bar`]: lays widgets out in a bar and renders it.
//! * [`popup`]: a declarative popup toolkit (text, buttons, sliders, progress
//!   bars, images, menus, notifications) usable from the window manager or from
//!   any standalone program.
//! * [`x`]: helpers to push a canvas to an X11 window (with rounded corners via
//!   the SHAPE extension).

pub mod bar;
pub mod color;
pub mod draw;
pub mod font;
pub mod geom;
pub mod images;
pub mod popup;
pub mod state;
pub mod theme;
pub mod widget;
pub mod x;

pub use bar::{Bar, BarPosition, BarStyle};
pub use color::Color;
pub use draw::{Align, Canvas, TextStyle};
pub use geom::Rect;
pub use popup::{Menu, Notification, Popup, PopupEvent, PopupManager, PopupPos};
pub use state::{GroupInfo, WindowInfo, WmState};
pub use theme::Theme;
pub use widget::{DrawCtx, Length, Widget, WidgetAction};
