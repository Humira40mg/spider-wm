//! A Spider configuration written in Rust, with a hand-made widget.
//!
//! Build it as your own window manager binary:
//!   cargo build --release --example custom_config
//! and put `exec /path/to/custom_config` in ~/.xinitrc.

use spider_extra::draw::{Align, Canvas};
use spider_extra::popup::Popup;
use spider_extra::widget::{builtin, Decorated, DrawCtx, GroupBox, Length, PowerLineShape, Spacer, TextBox, Widget, WidgetAction};
use spider_extra::{Color, WmState};
use spider_wm::Config;
use std::time::{Duration, Instant};

/// A custom widget: a pomodoro timer drawn as a progress ring.
/// Left click starts/stops, right click shows a popup.
struct Pomodoro {
    started: Option<Instant>,
    length: Duration,
    last_second: u64,
}

impl Widget for Pomodoro {
    fn name(&self) -> &str {
        "pomodoro"
    }

    fn length(&mut self, ctx: &DrawCtx) -> Length {
        Length::Fixed(ctx.height + 60.0)
    }

    fn poll(&mut self, _: &WmState) -> bool {
        // Redraw once per second while running.
        let s = self.started.map(|t| t.elapsed().as_secs()).unwrap_or(u64::MAX);
        let changed = s != self.last_second;
        self.last_second = s;
        changed
    }

    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        let t = ctx.theme;
        let r = ctx.height / 2.0 - 4.0;
        let (cx, cy) = (x + r + 4.0, ctx.height / 2.0);
        let frac = self.started.map(|s| (s.elapsed().as_secs_f32() / self.length.as_secs_f32()).min(1.0)).unwrap_or(0.0);
        cv.fill_circle(cx, cy, r, t.dim);
        // Pie slice for the elapsed fraction.
        let mut pts = vec![(cx, cy)];
        for i in 0..=40 {
            let a = -std::f32::consts::FRAC_PI_2 + frac * std::f32::consts::TAU * i as f32 / 40.0;
            pts.push((cx + a.cos() * r, cy + a.sin() * r));
        }
        cv.fill_polygon(&pts, Color::hex("#f38ba8").unwrap());
        let label = match self.started {
            Some(s) => {
                let left = self.length.saturating_sub(s.elapsed()).as_secs();
                format!("{:02}:{:02}", left / 60, left % 60)
            }
            None => "focus".into(),
        };
        let text_x = cx + r + 6.0;
        cv.draw_text_in(&label, text_x, x + w - text_x, cy, &t.text(), Align::Left);
    }

    fn click(&mut self, button: u8, _x: f32, _: &DrawCtx) -> Option<WidgetAction> {
        match button {
            1 => {
                self.started = if self.started.is_some() { None } else { Some(Instant::now()) };
                None
            }
            3 => Some(WidgetAction::Popup(Box::new(
                Popup::new("pomodoro")
                    .width(260)
                    .commands(true)
                    .title("Pomodoro")
                    .text("25 minutes of focus, then a break.")
                    .buttons(&[("notify Pomodoro | Break time!", "Notify me"), ("close_popups", "Close")]),
            ))),
            _ => None,
        }
    }
}

fn main() {
    let accent = Color::hex("#89b4fa").unwrap();
    let cfg = Config::default_config()
        .key("mod+shift+p", "notify Hello | from a Rust config")
        .widgets(move |_screen| {
            vec![
                Box::new(GroupBox::default()),
                Box::new(Decorated::new(builtin::current_layout()).powerline(Color::hex("#313244").unwrap(), PowerLineShape::ArrowRight)),
                Box::new(builtin::window_name()),
                Box::new(Pomodoro { started: None, length: Duration::from_secs(25 * 60), last_second: 0 }),
                Box::new(Spacer(Some(8.0))),
                // Any TextBox with a closure is a widget:
                Box::new(
                    TextBox::new("uptime")
                        .source(Some(Duration::from_secs(60)), |_| {
                            let s = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
                            let secs: f64 = s.split_whitespace().next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
                            format!("up {}h{:02}", (secs / 3600.0) as u64, ((secs % 3600.0) / 60.0) as u64)
                        }),
                ),
                Box::new(Decorated::new(builtin::clock("%H:%M").fg(Color::hex("#1e1e2e").unwrap())).rect(accent, 8.0)),
            ]
        });
    if let Err(e) = spider_wm::run(cfg) {
        eprintln!("spider: {e}");
    }
}
