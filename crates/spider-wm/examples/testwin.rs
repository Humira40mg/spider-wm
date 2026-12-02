//! Minimal X11 client used to test Spider without real applications.
//!
//! cargo run --example testwin -- [title] [class] [#color] [dialog]

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let title = args.first().cloned().unwrap_or_else(|| "testwin".into());
    let class = args.get(1).cloned().unwrap_or_else(|| "TestWin".into());
    let color = args.get(2).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).unwrap_or(0x45475a);
    let dialog = args.iter().any(|a| a == "dialog");

    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let intern = |n: &str| conn.intern_atom(false, n.as_bytes()).unwrap().reply().unwrap().atom;
    let (protocols, delete, net_name, utf8, wtype, wdialog) = (
        intern("WM_PROTOCOLS"),
        intern("WM_DELETE_WINDOW"),
        intern("_NET_WM_NAME"),
        intern("UTF8_STRING"),
        intern("_NET_WM_WINDOW_TYPE"),
        intern("_NET_WM_WINDOW_TYPE_DIALOG"),
    );
    let win = conn.generate_id()?;
    let (w, h) = if dialog { (320, 200) } else { (400, 300) };
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        win,
        root,
        0,
        0,
        w,
        h,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(color).event_mask(EventMask::KEY_PRESS | EventMask::STRUCTURE_NOTIFY),
    )?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, title.as_bytes())?;
    conn.change_property8(PropMode::REPLACE, win, net_name, utf8, title.as_bytes())?;
    let wm_class = format!("{}\0{}\0", class.to_lowercase(), class);
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, wm_class.as_bytes())?;
    conn.change_property32(PropMode::REPLACE, win, protocols, AtomEnum::ATOM, &[delete])?;
    if dialog {
        conn.change_property32(PropMode::REPLACE, win, wtype, AtomEnum::ATOM, &[wdialog])?;
    }
    conn.map_window(win)?;
    conn.flush()?;
    loop {
        match conn.wait_for_event()? {
            Event::ClientMessage(e) if e.data.as_data32()[0] == delete => break,
            Event::DestroyNotify(_) => break,
            _ => {}
        }
    }
    Ok(())
}
