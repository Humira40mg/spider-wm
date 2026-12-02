use super::{DrawCtx, Length, Widget, WidgetAction};
use crate::color::Color;
use crate::draw::{measure_text, Align, Canvas};
use crate::state::WmState;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupBoxStyle {
    /// Filled rounded block behind the current group.
    #[default]
    Block,
    /// Underline under the current group.
    Line,
    /// Only colours the text.
    Text,
}

/// Shows the groups (workspaces); click to switch, scroll to cycle.
pub struct GroupBox {
    pub style: GroupBoxStyle,
    /// Hide groups that have no window (except the visible ones).
    pub hide_unused: bool,
    pub active: Option<Color>,
    pub inactive: Option<Color>,
    pub highlight: Option<Color>,
    pub other_screen: Option<Color>,
    pub urgent: Option<Color>,
    pub padding: f32,
    pub radius: f32,
    spans: Vec<(usize, f32, f32)>,
    sig: String,
}

impl Default for GroupBox {
    fn default() -> Self {
        GroupBox {
            style: GroupBoxStyle::Block,
            hide_unused: false,
            active: None,
            inactive: None,
            highlight: None,
            other_screen: None,
            urgent: None,
            padding: 8.0,
            radius: 6.0,
            spans: Vec::new(),
            sig: String::new(),
        }
    }
}

impl GroupBox {
    fn visible(&self, s: &WmState) -> Vec<usize> {
        (0..s.groups.len())
            .filter(|&i| !self.hide_unused || s.groups[i].windows > 0 || s.groups[i].screen.is_some())
            .collect()
    }
}

impl Widget for GroupBox {
    fn name(&self) -> &str {
        "groupbox"
    }

    fn length(&mut self, ctx: &DrawCtx) -> Length {
        let st = ctx.theme.text();
        let w: f32 = self
            .visible(ctx.state)
            .iter()
            .map(|&i| measure_text(&ctx.state.groups[i].label, &st) + 2.0 * self.padding)
            .sum();
        Length::Fixed(w.ceil())
    }

    fn poll(&mut self, s: &WmState) -> bool {
        // Cheap change detection: redraw only when what we show changes.
        let sig = format!(
            "{}|{}",
            s.current_group,
            s.groups.iter().map(|g| format!("{}{}{}{:?}", g.label, g.windows, g.urgent, g.screen)).collect::<String>()
        );
        if sig != self.sig {
            self.sig = sig;
            return true;
        }
        false
    }

    fn draw(&mut self, cv: &mut Canvas, x: f32, _w: f32, ctx: &DrawCtx) {
        let t = ctx.theme;
        let s = ctx.state;
        let base = t.text();
        let mut cx = x;
        self.spans.clear();
        for i in self.visible(s) {
            let g = &s.groups[i];
            let tw = measure_text(&g.label, &base) + 2.0 * self.padding;
            let current = i == s.current_group;
            let on_other = g.screen.is_some() && !current;
            let hl = self.highlight.unwrap_or(t.accent);
            let mut fg = if g.windows > 0 { self.active.unwrap_or(t.fg) } else { self.inactive.unwrap_or(t.dim) };
            if g.urgent {
                fg = self.urgent.unwrap_or(t.urgent);
            }
            let inset = 3.0;
            match self.style {
                GroupBoxStyle::Block if current => {
                    cv.fill_rounded_rect(cx + 1.0, inset, tw - 2.0, ctx.height - 2.0 * inset, self.radius, hl);
                    fg = t.bg;
                }
                GroupBoxStyle::Line if current => {
                    cv.fill_rect(cx + 2.0, ctx.height - 3.0, tw - 4.0, 3.0, hl);
                    fg = hl;
                }
                GroupBoxStyle::Text if current => fg = hl,
                _ => {}
            }
            if on_other {
                let c = self.other_screen.unwrap_or(t.dim);
                cv.stroke_rounded_rect(cx + 1.0, inset, tw - 2.0, ctx.height - 2.0 * inset, self.radius, 1.0, c);
            }
            if g.windows > 0 && !current && self.style != GroupBoxStyle::Text {
                cv.fill_circle(cx + tw / 2.0, ctx.height - 4.0, 1.5, fg);
            }
            cv.draw_text_in(&g.label, cx, tw, ctx.height / 2.0, &t.text_color(fg), Align::Center);
            self.spans.push((i, cx - x, tw));
            cx += tw;
        }
    }

    fn click(&mut self, button: u8, x: f32, ctx: &DrawCtx) -> Option<WidgetAction> {
        match button {
            4 => Some(WidgetAction::Command("prev_group".into())),
            5 => Some(WidgetAction::Command("next_group".into())),
            _ => {
                let (i, _, _) = self.spans.iter().find(|(_, sx, sw)| x >= *sx && x < sx + sw)?;
                Some(WidgetAction::Command(format!("to_group {}", ctx.state.groups[*i].name)))
            }
        }
    }
}
