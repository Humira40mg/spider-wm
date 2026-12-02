//! Standalone popup built with Spider Extra — works under any window manager.
//!
//! cargo run -p spider-extra --example popup_demo

use spider_extra::popup::{run_standalone, Popup, PopupEvent, PopupPos};
use spider_extra::Color;
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let popup = Popup::new("demo")
        .width(360)
        .pos(PopupPos::Center)
        .radius(16.0)
        .border(2.0, Color::hex("#cba6f7").unwrap())
        .keyboard(true)
        .close_on_click(true)
        .timeout(Duration::from_secs(30))
        .title("Spider Extra")
        .text("Popups are plain Rust values. Drag the slider, use the arrow keys, press Enter or click a button.")
        .separator()
        .progress(0.72)
        .slider("brightness", 0.4)
        .custom(40.0, |cv, x, y, w, h| {
            // Free drawing: a little gradient badge.
            cv.fill_gradient(x, y, w, h, 10.0, Color::hex("#89b4fa").unwrap(), Color::hex("#f5c2e7").unwrap(), false);
        })
        .buttons(&[("ok", "OK"), ("cancel", "Cancel")]);

    for ev in run_standalone(popup)? {
        match ev {
            PopupEvent::Clicked { id, .. } => println!("clicked: {id}"),
            PopupEvent::Slider { id, value, .. } => println!("{id} = {value:.2}"),
            PopupEvent::Closed { .. } => println!("closed"),
        }
    }
    Ok(())
}
