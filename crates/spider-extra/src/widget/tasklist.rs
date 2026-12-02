use super::{DrawCtx, Length, Widget, WidgetAction};
use crate::draw::{Align, Canvas};
use crate::state::WmState;

/// One button per window of the current group (stretches).
/// Left click focuses, middle click closes.
pub struct TaskList {
    pub max_item_width: f32,
    pub radius: f32,
    spans: Vec<(u32, f32, f32)>,
    sig: String,
}

impl Default for TaskList {
    fn default() -> Self {
        TaskList { max_item_width: 220.0, radius: 6.0, spans: Vec::new(), sig: String::new() }
    }
}

impl Widget for TaskList {
    fn name(&self) -> &str {
        "tasklist"
    }
    fn length(&mut self, _: &DrawCtx) -> Length {
        Length::Stretch
    }
    fn poll(&mut self, s: &WmState) -> bool {
        let sig: String = s.windows.iter().map(|w| format!("{}{}{}{};", w.id, w.title, w.focused, w.urgent)).collect();
        if sig != self.sig {
            self.sig = sig;
            return true;
        }
        false
    }
    fn draw(&mut self, cv: &mut Canvas, x: f32, w: f32, ctx: &DrawCtx) {
        self.spans.clear();
        let n = ctx.state.windows.len();
        if n == 0 {
            return;
        }
        let iw = (w / n as f32).min(self.max_item_width);
        let t = ctx.theme;
        for (i, win) in ctx.state.windows.iter().enumerate() {
            let ix = x + i as f32 * iw;
            let fg = if win.urgent {
                t.urgent
            } else if win.focused {
                t.fg
            } else {
                t.dim
            };
            if win.focused {
                cv.fill_rounded_rect(ix + 2.0, 3.0, iw - 4.0, ctx.height - 6.0, self.radius, t.accent.with_alpha(60));
            }
            let title = if win.floating { format!("▫ {}", win.title) } else { win.title.clone() };
            cv.draw_text_in(&title, ix + 8.0, iw - 16.0, ctx.height / 2.0, &t.text_color(fg), Align::Left);
            self.spans.push((win.id, ix - x, iw));
        }
    }
    fn click(&mut self, button: u8, x: f32, _: &DrawCtx) -> Option<WidgetAction> {
        let (id, _, _) = self.spans.iter().find(|(_, sx, sw)| x >= *sx && x < sx + sw)?;
        match button {
            1 => Some(WidgetAction::Command(format!("focus_window {id}"))),
            2 => Some(WidgetAction::Command(format!("kill_window {id}"))),
            _ => None,
        }
    }
}
