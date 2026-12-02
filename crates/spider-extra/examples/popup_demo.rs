//! Standalone popup built with Spider Extra — works under any window manager.
//!
//! cargo run -p spider-extra --example popup_demo

use spider_extra::popup::{run_standalone, ItemKind, Popup, PopupEvent, PopupPos};
use spider_extra::{Align, Color, Theme};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t = Theme::default();
    let accent = Color::hex("#cba6f7").unwrap();
    let popup = Popup::new("demo")
        .width(380)
        .height(300)
        .pos(PopupPos::Center)
        .radius(16.0)
        .border(2.0, accent)
        .close_on_click(false)
        .keyboard(true)
        .hide_on_mouse_leave(Duration::from_millis(300))
        .timeout(Duration::from_secs(60))
        // Relative layout (PopupRelativeLayout): fractions of the popup size.
        .place(0.05, 0.03, 0.9, 0.15, ItemKind::text("Spider Extra", t.text_color(t.fg), Align::Center))
        .place(0.05, 0.2, 0.2, 0.6, ItemKind::rect(t.dim.with_alpha(60), 10.0))
        // Vertical slider whose callback updates the label below it, live.
        .place(0.05, 0.22, 0.2, 0.48, ItemKind::vslider(0.4, accent, t.dim.with_alpha(90)))
        .named("level")
        .on_change(|ctl, v| ctl.set_text("level_pct", &format!("{:.0}%", v * 100.0)))
        .place(0.05, 0.7, 0.2, 0.1, ItemKind::text("40%", t.text_color(t.dim), Align::Center))
        .named("level_pct")
        .place(
            0.3,
            0.2,
            0.65,
            0.6,
            ItemKind::wrapped_text(
                "Drag the slider, use the arrow keys or click a button. The popup closes when the mouse leaves it.",
                t.text(),
                Align::Left,
            ),
        )
        .place(0.05, 0.84, 0.43, 0.12, ItemKind::button("Max", t.text(), t.dim.with_alpha(90), accent, 8.0))
        .on_click(|ctl| {
            ctl.set_value("level", 1.0);
            ctl.set_text("level_pct", "100%");
        })
        .place(0.52, 0.84, 0.43, 0.12, ItemKind::button("Close", t.text(), t.dim.with_alpha(90), accent, 8.0))
        .on_click(|ctl| ctl.close());

    for ev in run_standalone(popup)? {
        match ev {
            PopupEvent::Clicked { id, .. } => println!("clicked: {id}"),
            PopupEvent::Slider { id, value, .. } => println!("{id} = {value:.2}"),
            PopupEvent::Command { command, .. } => println!("command: {command}"),
            PopupEvent::Closed { .. } => println!("closed"),
        }
    }
    Ok(())
}
