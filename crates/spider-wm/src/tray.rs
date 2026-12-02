//! System tray (freedesktop System Tray / XEMBED).
//!
//! Spider owns the `_NET_SYSTEM_TRAY_Sn` selection; applications (nm-applet,
//! Discord, blueman…) dock their icons into a container window. The
//! container is either placed inside the bar, over the `systray` widget, or
//! shown as a small rounded popup by the `toggle_systray` command.

use crate::config::SystrayCfg;
use spider_extra::x::shape_from_alpha;
use spider_extra::{Canvas, Color, Rect};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask,
    PropMode, SetMode, StackMode, Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::CURRENT_TIME;

type R<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Hidden,
    /// Inside a bar window at (x, y).
    Bar(Window, i32, i32),
    /// Top-level popup.
    Popup,
}

pub struct Tray {
    pub win: Window,
    root: Window,
    opcode: u32,
    xembed: u32,
    pub icons: Vec<Window>,
    pub cfg: SystrayCfg,
    pub place: Place,
    bg: Color,
    size: (u32, u32),
    mapped: bool,
}

fn atom(conn: &RustConnection, name: &str) -> Option<u32> {
    Some(conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom)
}

impl Tray {
    /// Takes the tray selection. `None` when another tray already runs.
    pub fn new(conn: &RustConnection, screen: usize, cfg: SystrayCfg, bg: Color) -> Option<Tray> {
        let root = conn.setup().roots[screen].root;
        let sel = atom(conn, &format!("_NET_SYSTEM_TRAY_S{screen}"))?;
        if conn.get_selection_owner(sel).ok()?.reply().ok()?.owner != x11rb::NONE {
            eprintln!("spider: another system tray is running, systray disabled");
            return None;
        }
        let win = conn.generate_id().ok()?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            root,
            -100,
            -100,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(bg.pixel())
                .event_mask(EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT),
        )
        .ok()?;
        let _ = conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"spider-tray\0spider-tray\0");
        if let Some(orient) = atom(conn, "_NET_SYSTEM_TRAY_ORIENTATION") {
            let _ = conn.change_property32(PropMode::REPLACE, win, orient, AtomEnum::CARDINAL, &[0]);
        }
        conn.set_selection_owner(win, sel, CURRENT_TIME).ok()?;
        if conn.get_selection_owner(sel).ok()?.reply().ok()?.owner != win {
            return None;
        }
        let manager = atom(conn, "MANAGER")?;
        let ev = ClientMessageEvent::new(32, root, manager, [CURRENT_TIME, sel, win, 0, 0]);
        let _ = conn.send_event(false, root, EventMask::STRUCTURE_NOTIFY, ev);
        let _ = conn.flush();
        Some(Tray {
            win,
            root,
            opcode: atom(conn, "_NET_SYSTEM_TRAY_OPCODE")?,
            xembed: atom(conn, "_XEMBED")?,
            icons: Vec::new(),
            cfg,
            place: Place::Hidden,
            bg,
            size: (1, 1),
            mapped: false,
        })
    }

    /// Width needed by the icons.
    pub fn content_width(&self) -> u32 {
        let (s, p) = (self.cfg.icon_size, self.cfg.padding);
        if self.icons.is_empty() {
            0
        } else {
            p + self.icons.len() as u32 * (s + p)
        }
    }

    fn layout(&self, conn: &RustConnection) {
        let (s, p) = (self.cfg.icon_size, self.cfg.padding);
        let y = (self.size.1.saturating_sub(s)) / 2;
        for (i, icon) in self.icons.iter().enumerate() {
            let x = p + i as u32 * (s + p);
            let _ = conn.configure_window(*icon, &ConfigureWindowAux::new().x(x as i32).y(y as i32).width(s).height(s));
        }
    }

    fn resize(&mut self, conn: &RustConnection, w: u32, h: u32, rounded: bool) -> R<()> {
        let (w, h) = (w.max(1), h.max(1));
        if self.size != (w, h) {
            self.size = (w, h);
            conn.configure_window(self.win, &ConfigureWindowAux::new().width(w).height(h))?;
            if rounded && self.cfg.radius > 0.0 {
                let mut cv = Canvas::new(w, h);
                cv.clear(Color::TRANSPARENT);
                cv.fill_rounded_rect(0.0, 0.0, w as f32, h as f32, self.cfg.radius, self.bg);
                shape_from_alpha(conn, self.win, &cv)?;
            }
            self.layout(conn);
        }
        Ok(())
    }

    /// Puts the container inside `bar` at (x, y), sized for the icons.
    pub fn place_in_bar(&mut self, conn: &RustConnection, bar: Window, x: i32, y: i32, h: u32, bg: Color) -> R<()> {
        if self.bg != bg {
            self.bg = bg;
            conn.change_window_attributes(self.win, &ChangeWindowAttributesAux::new().background_pixel(bg.pixel()))?;
            conn.clear_area(false, self.win, 0, 0, 0, 0)?;
        }
        let w = self.content_width();
        self.resize(conn, w, h, false)?;
        if self.place != Place::Bar(bar, x, y) {
            if !matches!(self.place, Place::Bar(b, _, _) if b == bar) {
                conn.reparent_window(self.win, bar, x as i16, y as i16)?;
            } else {
                conn.configure_window(self.win, &ConfigureWindowAux::new().x(x).y(y))?;
            }
            self.place = Place::Bar(bar, x, y);
        }
        if (w > 0) != self.mapped {
            self.mapped = w > 0;
            if self.mapped {
                conn.map_window(self.win)?;
            } else {
                conn.unmap_window(self.win)?;
            }
        }
        Ok(())
    }

    /// Moves the container back to the root window (before a bar is destroyed).
    pub fn detach(&mut self, conn: &RustConnection) -> R<()> {
        if matches!(self.place, Place::Bar(..)) {
            conn.unmap_window(self.win)?;
            conn.reparent_window(self.win, self.root, -100, -100)?;
            self.place = Place::Hidden;
            self.mapped = false;
        }
        Ok(())
    }

    /// Shows the icons in a popup in the top-right corner of `area`, or hides it.
    pub fn toggle_popup(&mut self, conn: &RustConnection, area: Rect) -> R<()> {
        if self.place == Place::Popup {
            conn.unmap_window(self.win)?;
            self.place = Place::Hidden;
            self.mapped = false;
            return Ok(());
        }
        self.detach(conn)?;
        let h = self.cfg.icon_size + 2 * self.cfg.padding_y;
        let w = self.content_width().max(self.cfg.popup_min_width);
        self.resize(conn, w, h, true)?;
        let (x, y) = (area.right() - w as i32 - self.cfg.popup_margin, area.y + self.cfg.popup_margin);
        conn.configure_window(self.win, &ConfigureWindowAux::new().x(x).y(y).stack_mode(StackMode::ABOVE))?;
        conn.map_window(self.win)?;
        self.place = Place::Popup;
        self.mapped = true;
        Ok(())
    }

    fn dock(&mut self, conn: &RustConnection, icon: Window) -> R<()> {
        if self.icons.contains(&icon) {
            return Ok(());
        }
        conn.change_window_attributes(icon, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY))?;
        // If Spider stops, the icon goes back to the root window instead of
        // being destroyed with the container.
        conn.change_save_set(SetMode::INSERT, icon)?;
        conn.reparent_window(icon, self.win, 0, 0)?;
        conn.map_window(icon)?;
        // XEMBED_EMBEDDED_NOTIFY
        let ev = ClientMessageEvent::new(32, icon, self.xembed, [CURRENT_TIME, 0, 0, self.win, 0]);
        conn.send_event(false, icon, EventMask::NO_EVENT, ev)?;
        self.icons.push(icon);
        self.relayout(conn)
    }

    fn relayout(&mut self, conn: &RustConnection) -> R<()> {
        if self.place == Place::Popup {
            let w = self.content_width().max(self.cfg.popup_min_width);
            let h = self.size.1;
            self.resize(conn, w, h, true)?;
        }
        self.layout(conn);
        Ok(())
    }

    /// Handles an X event. `Some(true)` = the icon list changed (the bar must
    /// be laid out again), `Some(false)` = handled, `None` = not for the tray.
    pub fn handle(&mut self, conn: &RustConnection, ev: &Event) -> Option<bool> {
        let r: R<Option<bool>> = (|| {
            Ok(match ev {
                Event::ClientMessage(e) if e.window == self.win && e.type_ == self.opcode => {
                    let d = e.data.as_data32();
                    // SYSTEM_TRAY_REQUEST_DOCK = 0
                    if d[1] == 0 {
                        self.dock(conn, d[2])?;
                        Some(true)
                    } else {
                        Some(false)
                    }
                }
                Event::DestroyNotify(e) if self.icons.contains(&e.window) => {
                    self.icons.retain(|&w| w != e.window);
                    self.relayout(conn)?;
                    Some(true)
                }
                Event::ReparentNotify(e) if self.icons.contains(&e.window) && e.parent != self.win => {
                    self.icons.retain(|&w| w != e.window);
                    self.relayout(conn)?;
                    Some(true)
                }
                Event::MapRequest(e) if e.parent == self.win => {
                    conn.map_window(e.window)?;
                    Some(false)
                }
                // Icons do not choose their size.
                Event::ConfigureRequest(e) if e.parent == self.win => {
                    self.layout(conn);
                    Some(false)
                }
                _ => None,
            })
        })();
        r.unwrap_or(Some(false))
    }
}
