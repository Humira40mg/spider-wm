//! Declarative widget description, used by the TOML configuration so that
//! widgets can be configured (and custom script widgets created) without
//! recompiling.

use super::builtin;
use super::{Decorated, Decoration, Graph, GroupBox, GroupBoxStyle, Separator, Spacer, TaskList, TextBox, Widget, WidgetAction};
use super::misc::{AnalogueClock, AnimatedImage, Image};
use crate::color::Color;
use crate::draw::Align;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct WidgetSpec {
    /// Widget type: groupbox, window_name, clock, cpu, memory, battery,
    /// volume, net, load, thermal, backlight, disk, script, text, launcher,
    /// current_layout, window_count, chord, tasklist, spacer, sep, graph,
    /// image, analogue_clock, quick_exit, var.
    #[serde(rename = "type")]
    pub kind: String,
    pub text: Option<String>,
    /// Format string (`{}` = value) for text widgets, or strftime for clocks.
    pub format: Option<String>,
    /// Shell command for `script` / `launcher`.
    pub command: Option<String>,
    /// Refresh interval in seconds.
    pub interval: Option<f64>,
    pub fg: Option<Color>,
    pub font: Option<String>,
    pub size: Option<f32>,
    pub padding: Option<f32>,
    pub width: Option<f32>,
    pub align: Option<Align>,
    pub stretch: Option<bool>,
    /// Network interface / thermal zone / mount point / graph source / png
    /// path / variable name for `var` (default `status`).
    pub source: Option<String>,
    pub style: Option<GroupBoxStyle>,
    pub hide_unused: Option<bool>,
    /// WM commands run on click (e.g. `"spawn pavucontrol"`, `"menu power"`).
    pub on_click: Option<String>,
    pub on_middle_click: Option<String>,
    pub on_right_click: Option<String>,
    pub on_scroll_up: Option<String>,
    pub on_scroll_down: Option<String>,
    /// animated_image: pause on battery.
    pub pause_on_battery: Option<bool>,
    pub decorations: Vec<Decoration>,
    pub decoration_padding: Option<f32>,
}

impl WidgetSpec {
    pub fn new(kind: &str) -> Self {
        WidgetSpec { kind: kind.into(), ..Default::default() }
    }

    fn apply_text(&self, mut t: TextBox) -> TextBox {
        if let Some(c) = self.fg {
            t = t.fg(c);
        }
        if let Some(f) = &self.font {
            t = t.font(f.clone());
        }
        if let Some(s) = self.size {
            t = t.size(s);
        }
        if let Some(p) = self.padding {
            t = t.padding(p);
        }
        if let Some(a) = self.align {
            t = t.align(a);
        }
        if let Some(s) = self.stretch {
            t = t.stretch(s);
        }
        if let Some(w) = self.width {
            t = t.min_width(w).max_width(w);
        }
        if let (Some(f), false) = (&self.format, self.kind == "clock") {
            t = t.format(f.clone());
        }
        if let Some(iv) = self.interval {
            t = t.interval(Duration::from_secs_f64(iv));
        }
        t
    }

    /// Builds the widget. Unknown types return an error message.
    pub fn build(&self) -> Result<Box<dyn Widget>, String> {
        let iv = self.interval.map(Duration::from_secs_f64);
        let text_widget: Option<TextBox> = match self.kind.as_str() {
            "clock" => Some(builtin::clock(self.format.as_deref().unwrap_or(""))),
            "cpu" => Some(builtin::cpu()),
            "memory" | "mem" => Some(builtin::memory()),
            "battery" => Some(builtin::battery()),
            "volume" => Some(builtin::volume()),
            "net" => Some(builtin::net(self.source.clone())),
            "load" => Some(builtin::load()),
            "thermal" => Some(builtin::thermal(self.source.clone())),
            "backlight" => Some(builtin::backlight()),
            "disk" => Some(builtin::disk(self.source.clone())),
            "script" => Some(builtin::script(
                self.command.as_deref().ok_or("script widget needs `command`")?,
                iv.unwrap_or(Duration::from_secs(5)),
            )),
            "text" | "textbox" => Some(builtin::text(self.text.as_deref().unwrap_or(""))),
            "launcher" => Some(builtin::launcher(
                self.text.as_deref().unwrap_or("▶"),
                self.command.as_deref().ok_or("launcher widget needs `command`")?,
            )),
            "current_layout" => Some(builtin::current_layout()),
            "window_name" => Some(builtin::window_name()),
            "window_count" => Some(builtin::window_count()),
            "chord" => Some(builtin::chord()),
            "var" => Some(builtin::var(self.source.as_deref().unwrap_or("status"))),
            "quick_exit" => Some(builtin::quick_exit()),
            _ => None,
        };
        let mut w: Box<dyn Widget> = if let Some(t) = text_widget {
            let mut t = self.apply_text(t);
            for (b, c) in [
                (1, &self.on_click),
                (2, &self.on_middle_click),
                (3, &self.on_right_click),
                (4, &self.on_scroll_up),
                (5, &self.on_scroll_down),
            ] {
                if let Some(cmd) = c {
                    // User handlers take precedence over built-in ones.
                    t = TextBox::prepend_action(t, b, WidgetAction::Command(cmd.clone()));
                }
            }
            Box::new(t)
        } else {
            match self.kind.as_str() {
                "groupbox" => {
                    let mut g = GroupBox::default();
                    g.style = self.style.unwrap_or_default();
                    g.hide_unused = self.hide_unused.unwrap_or(false);
                    g.padding = self.padding.unwrap_or(8.0);
                    g.highlight = self.fg;
                    Box::new(g)
                }
                "tasklist" => Box::new(TaskList::default()),
                "spacer" => Box::new(Spacer(self.width)),
                "sep" | "separator" => Box::new(Separator { color: self.fg, padding: self.padding.unwrap_or(6.0), ..Default::default() }),
                "graph" => {
                    let mut g = match self.source.as_deref().unwrap_or("cpu") {
                        "memory" | "mem" => Graph::memory(),
                        "net" => Graph::net(),
                        _ => Graph::cpu(),
                    };
                    g.color = self.fg;
                    if let Some(wd) = self.width {
                        g.width = wd;
                    }
                    if let Some(i) = iv {
                        g.interval = i;
                    }
                    Box::new(g)
                }
                "image" => {
                    let mut i = Image::new(self.source.as_deref().ok_or("image widget needs `source` (image path)")?);
                    if let Some(c) = &self.on_click {
                        i = i.on_click(WidgetAction::Command(c.clone()));
                    }
                    Box::new(i)
                }
                "analogue_clock" => Box::new(AnalogueClock::default()),
                "systray" => Box::new(super::Systray::default()),
                "animated_image" | "gif" => {
                    let mut a = AnimatedImage::new(self.source.as_deref().ok_or("animated_image needs `source` (gif path)")?);
                    if let Some(p) = self.padding {
                        a = a.margin(p);
                    }
                    if let Some(i) = self.interval {
                        a = a.frame_interval(Duration::from_secs_f64(i));
                    }
                    if let Some(c) = &self.on_click {
                        a = a.on_click(WidgetAction::Command(c.clone()));
                    }
                    Box::new(a.pause_on_battery(self.pause_on_battery.unwrap_or(false)))
                }
                other => return Err(format!("unknown widget type `{other}`")),
            }
        };
        if !self.decorations.is_empty() {
            let mut d = Decorated::boxed(w);
            d.decorations = self.decorations.clone();
            if let Some(p) = self.decoration_padding {
                d.padding_x = p;
            }
            w = Box::new(d);
        }
        Ok(w)
    }
}

impl TextBox {
    /// Adds a click action that wins over previously registered ones.
    pub fn prepend_action(mut t: TextBox, button: u8, a: WidgetAction) -> TextBox {
        t.actions.insert(0, (button, super::ClickHandler::Fixed(a)));
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn build_all() {
        for k in [
            "groupbox", "window_name", "clock", "cpu", "memory", "battery", "volume", "net", "load", "thermal",
            "backlight", "disk", "text", "current_layout", "window_count", "chord", "tasklist", "spacer", "sep",
            "graph", "analogue_clock", "quick_exit", "var",
        ] {
            assert!(WidgetSpec::new(k).build().is_ok(), "{k}");
        }
        assert!(WidgetSpec::new("nope").build().is_err());
        assert!(WidgetSpec::new("script").build().is_err());
    }
}
