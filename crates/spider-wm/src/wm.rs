//! The window manager core: X11 event handling, groups, screens, focus.
//!
//! Design: every command mutates the model (clients, groups, screens) and then
//! calls [`Wm::refresh`], which pushes the model to the X server (geometry,
//! mapping, stacking, focus, EWMH properties). Requests are only sent when a
//! value actually changes, so `refresh` is cheap.

use crate::command::{Cmd, Dir};
use crate::config::{Activation, Config};
use crate::ipc::Ipc;
use crate::keys::{self, KeyMap};
use crate::layout::{self, Layout};
use crate::xutil::{self, Atoms};
use spider_extra::bar::{Bar, BarPosition};
use spider_extra::popup::{Menu, Notification, Popup, PopupEvent, PopupManager, PopupPos, Urgency};
use spider_extra::x::{put_canvas, put_canvas_region, shape_from_alpha};
use spider_extra::{GroupInfo, Rect, WidgetAction, WindowInfo, WmState};
use std::collections::HashMap;
use std::error::Error;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::xinerama::ConnectionExt as _;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};

pub type R<T> = Result<T, Box<dyn Error>>;

/// Pseudo group index of hidden scratchpad windows.
const SCRATCH: usize = usize::MAX;

macro_rules! log {
    ($($t:tt)*) => { eprintln!("spider: {}", format!($($t)*)) };
}
macro_rules! debug {
    ($($t:tt)*) => { if std::env::var_os("SPIDER_DEBUG").is_some() { eprintln!("spider[debug]: {}", format!($($t)*)) } };
}

pub struct Client {
    pub win: Window,
    pub title: String,
    pub class: String,
    pub instance: String,
    pub wtype: String,
    pub group: usize,
    pub floating: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub urgent: bool,
    /// Pinned on every group: follows its screen when the group changes.
    pub sticky: bool,
    /// Geometry used when floating (X geometry: border outside).
    pub float_geom: Rect,
    geom: Option<(Rect, u32)>,
    mapped: bool,
    ignore_unmaps: u32,
    accepts_input: bool,
    take_focus: bool,
    can_delete: bool,
    scratch: Option<String>,
    border_pixel: u32,
    /// Hidden by moving it off-screen instead of unmapping it.
    keep_rendered: bool,
}

impl Client {
    fn is_tiled(&self) -> bool {
        !self.floating && !self.fullscreen && !self.minimized && !self.maximized
    }
}

pub struct Group {
    pub name: String,
    pub label: String,
    layouts: Vec<Box<dyn Layout>>,
    layout: usize,
    /// Windows in layout order.
    pub windows: Vec<Window>,
    pub focus: Option<Window>,
    history: Vec<Window>,
    pub screen: Option<usize>,
    spawn: Vec<String>,
    spawned: bool,
}

struct BarWin {
    win: Window,
    gc: Gcontext,
    bar: Bar,
    rect: Rect,
    shaped: bool,
}

pub struct Screen {
    pub geom: Rect,
    pub group: usize,
    prev_group: usize,
    bar: Option<BarWin>,
    bar_visible: bool,
    /// Last stacking order sent to the server (see `layout_screen`).
    last_stack: Vec<Window>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum DragKind {
    Move,
    /// Edges being dragged on each axis: -1 = left/top, 1 = right/bottom,
    /// 0 = that axis keeps its size.
    Resize(i8, i8),
}

const MIN_FLOAT_W: i32 = 40;
const MIN_FLOAT_H: i32 = 30;

/// Which edges a resize grabs, from where the pointer is in the window:
/// the outer thirds pick that side (corners and edges), the middle third
/// leaves the axis alone. From the very centre, the nearest corner wins.
fn resize_edges(r: Rect, px: i32, py: i32) -> (i8, i8) {
    let zone = |p: i32, start: i32, len: u32| {
        let t = (p - start) as f32 / len.max(1) as f32;
        if t < 1.0 / 3.0 {
            -1
        } else if t > 2.0 / 3.0 {
            1
        } else {
            0
        }
    };
    let (ex, ey) = (zone(px, r.x, r.w), zone(py, r.y, r.h));
    if ex == 0 && ey == 0 {
        let half = |p: i32, start: i32, len: u32| if p < start + len as i32 / 2 { -1 } else { 1 };
        return (half(px, r.x, r.w), half(py, r.y, r.h));
    }
    (ex, ey)
}

/// `start` resized by a pointer move of (dx, dy) on the grabbed edges;
/// the opposite edges stay where they were.
fn resized(start: Rect, (ex, ey): (i8, i8), dx: i32, dy: i32) -> Rect {
    let axis = |pos: i32, len: u32, edge: i8, d: i32, min: i32| -> (i32, u32) {
        let len = len as i32;
        match edge {
            1 => (pos, (len + d).max(min) as u32),
            -1 => {
                let l = (len - d).max(min);
                (pos + len - l, l as u32)
            }
            _ => (pos, len as u32),
        }
    };
    let (x, w) = axis(start.x, start.w, ex, dx, MIN_FLOAT_W);
    let (y, h) = axis(start.y, start.h, ey, dy, MIN_FLOAT_H);
    Rect::new(x, y, w, h)
}

/// X cursor-font glyph shown while dragging.
fn drag_cursor_glyph(kind: DragKind) -> u16 {
    match kind {
        DragKind::Move => 52,            // XC_fleur
        DragKind::Resize(-1, -1) => 134, // XC_top_left_corner
        DragKind::Resize(1, -1) => 136,  // XC_top_right_corner
        DragKind::Resize(-1, 1) => 12,   // XC_bottom_left_corner
        DragKind::Resize(1, 1) => 14,    // XC_bottom_right_corner
        DragKind::Resize(-1, 0) => 70,   // XC_left_side
        DragKind::Resize(1, 0) => 96,    // XC_right_side
        DragKind::Resize(0, -1) => 138,  // XC_top_side
        _ => 16,                         // XC_bottom_side
    }
}

struct Drag {
    win: Window,
    kind: DragKind,
    ptr: (i32, i32),
    start: Rect,
}

/// Dragging the gap between two tiled windows (`a` left of / above `b`).
struct BorderDrag {
    screen: usize,
    a: Window,
    b: Window,
    vertical: bool,
    /// Pointer coordinate on the drag axis when the drag started.
    ptr: i32,
    /// Border position (middle of the gap) when the drag started.
    start: i32,
}

/// Widest gap that can be grabbed to move a tiled border.
const MAX_GRAB_GAP: i32 = 64;

/// The border between two tiled windows whose gap contains (x, y):
/// `(a, b, vertical, middle of the gap)`, `a` being left of or above `b`.
/// `wins` holds outer geometries (borders included).
fn border_at(wins: &[(Window, Rect)], x: i32, y: i32) -> Option<(Window, Window, bool, i32)> {
    let mut best: Option<(i32, (Window, Window, bool, i32))> = None;
    let mut consider = |gap: i32, hit: (Window, Window, bool, i32)| {
        if best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, hit));
        }
    };
    for &(a, ra) in wins {
        for &(b, rb) in wins {
            if a == b {
                continue;
            }
            let in_rows = ra.y <= y && y < ra.bottom() && rb.y <= y && y < rb.bottom();
            if in_rows && ra.right() <= x && x <= rb.x && rb.x - ra.right() <= MAX_GRAB_GAP {
                consider(rb.x - ra.right(), (a, b, true, (ra.right() + rb.x) / 2));
            }
            let in_cols = ra.x <= x && x < ra.right() && rb.x <= x && x < rb.right();
            if in_cols && ra.bottom() <= y && y <= rb.y && rb.y - ra.bottom() <= MAX_GRAB_GAP {
                consider(rb.y - ra.bottom(), (a, b, false, (ra.bottom() + rb.y) / 2));
            }
        }
    }
    best.map(|(_, hit)| hit)
}

const CURSOR_NORMAL: usize = 0;
const CURSOR_H_RESIZE: usize = 1;
const CURSOR_V_RESIZE: usize = 2;

pub struct Wm {
    pub conn: RustConnection,
    root: Window,
    depth: u8,
    atoms: Atoms,
    pub cfg: Config,
    config_path: Option<PathBuf>,
    modkey: u16,
    pub clients: HashMap<Window, Client>,
    pub groups: Vec<Group>,
    pub screens: Vec<Screen>,
    pub current_screen: usize,
    keymap: KeyMap,
    keybinds: HashMap<(u16, u32), Cmd>,
    mode: Option<String>,
    mode_binds: HashMap<(u16, u32), Cmd>,
    mousebinds: Vec<(u16, u8, String)>,
    pub popups: PopupManager,
    drag: Option<Drag>,
    border_drag: Option<BorderDrag>,
    /// Root cursors: normal, ↔, ↕ (CURSOR_*).
    cursors: [Cursor; 3],
    root_cursor: usize,
    docks: HashMap<Window, [u32; 4]>,
    float_stack: Vec<Window>,
    pending_scratch: Vec<String>,
    x_focus: Option<Window>,
    check_win: Window,
    last_enter: (i16, i16),
    bars_dirty: bool,
    /// Texts set over IPC (`set_var`), shown by `var` widgets.
    vars: std::collections::BTreeMap<String, String>,
    /// When temporary vars (`set_var_for`) disappear.
    var_expiry: HashMap<String, Instant>,
    /// `ask` requests waiting for a click: popup name → (client, labels).
    pending_asks: HashMap<String, (std::os::unix::net::UnixStream, Vec<String>)>,
    ask_seq: u64,
    pub running: bool,
    pub restart: bool,
    ipc: Option<Ipc>,
    startup_error: Option<String>,
    tray: Option<crate::tray::Tray>,
    /// (client list, desktop count, current desktop, names) last written.
    ewmh_cache: Option<(Vec<Window>, u32, u32, Vec<u8>)>,
}

impl Wm {
    // ------------------------------------------------------------------
    // Setup
    // ------------------------------------------------------------------

    pub fn new(cfg: Config, config_path: Option<PathBuf>, config_error: Option<String>) -> R<Wm> {
        let (conn, screen_num) = RustConnection::connect(None)?;
        let setup_screen = conn.setup().roots[screen_num].clone();
        let root = setup_screen.root;

        // Become the window manager (fails if another one runs).
        let mask = EventMask::SUBSTRUCTURE_REDIRECT
            | EventMask::SUBSTRUCTURE_NOTIFY
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::BUTTON_PRESS;
        if conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(mask))?.check().is_err() {
            return Err("another window manager is already running".into());
        }
        let atoms = Atoms::new(&conn)?.reply()?;
        let modkey = keys::modmask(&cfg.general.modkey).unwrap_or(keys::MOD4);
        let popups = PopupManager::new(&conn, screen_num);

        let check_win = conn.generate_id()?;
        conn.create_window(0, check_win, root, -1, -1, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;

        let mut wm = Wm {
            conn,
            root,
            depth: setup_screen.root_depth,
            atoms,
            cfg,
            config_path,
            modkey,
            clients: HashMap::new(),
            groups: Vec::new(),
            screens: Vec::new(),
            current_screen: 0,
            keymap: KeyMap::default(),
            keybinds: HashMap::new(),
            mode: None,
            mode_binds: HashMap::new(),
            mousebinds: Vec::new(),
            popups,
            drag: None,
            border_drag: None,
            cursors: [NONE; 3],
            root_cursor: CURSOR_NORMAL,
            docks: HashMap::new(),
            float_stack: Vec::new(),
            pending_scratch: Vec::new(),
            x_focus: None,
            check_win,
            last_enter: (-1, -1),
            bars_dirty: true,
            vars: Default::default(),
            var_expiry: HashMap::new(),
            pending_asks: HashMap::new(),
            ask_seq: 0,
            running: true,
            restart: false,
            ipc: None,
            startup_error: config_error,
            tray: None,
            ewmh_cache: None,
        };
        wm.popups.theme = wm.cfg.theme.clone();
        wm.setup_ewmh()?;
        wm.set_cursor()?;
        wm.build_groups(None);
        wm.detect_screens()?;
        wm.load_keymap()?;
        wm.grab_bindings()?;
        wm.create_bars()?;
        wm.start_tray(false);
        if wm.conn.extension_information(randr::X11_EXTENSION_NAME)?.is_some() {
            let _ = wm.conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE);
        }
        wm.scan_existing()?;
        match Ipc::bind() {
            Ok(i) => wm.ipc = Some(i),
            Err(e) => log!("IPC disabled: {e}"),
        }
        wm.refresh()?;
        Ok(wm)
    }

    fn setup_ewmh(&mut self) -> R<()> {
        let a = &self.atoms;
        let supported = [
            a._NET_SUPPORTED, a._NET_SUPPORTING_WM_CHECK, a._NET_WM_NAME, a._NET_CLIENT_LIST, a._NET_ACTIVE_WINDOW,
            a._NET_CURRENT_DESKTOP, a._NET_NUMBER_OF_DESKTOPS, a._NET_DESKTOP_NAMES, a._NET_WM_DESKTOP,
            a._NET_CLOSE_WINDOW, a._NET_WM_STATE, a._NET_WM_STATE_FULLSCREEN, a._NET_WM_STATE_DEMANDS_ATTENTION, a._NET_WM_STATE_STICKY,
            a._NET_WM_STATE_HIDDEN, a._NET_WM_WINDOW_TYPE, a._NET_WM_STRUT, a._NET_WM_STRUT_PARTIAL,
        ];
        let c = &self.conn;
        c.change_property32(PropMode::REPLACE, self.root, a._NET_SUPPORTED, AtomEnum::ATOM, &supported)?;
        for w in [self.root, self.check_win] {
            c.change_property32(PropMode::REPLACE, w, a._NET_SUPPORTING_WM_CHECK, AtomEnum::WINDOW, &[self.check_win])?;
        }
        c.change_property8(PropMode::REPLACE, self.check_win, a._NET_WM_NAME, a.UTF8_STRING, self.cfg.general.wmname.as_bytes())?;
        Ok(())
    }

    /// Shows a cursor matching the drag on the active button grab.
    fn set_drag_cursor(&self, kind: DragKind, time: Timestamp) -> R<()> {
        let font = self.conn.generate_id()?;
        self.conn.open_font(font, b"cursor")?;
        let cursor = self.conn.generate_id()?;
        let glyph = drag_cursor_glyph(kind);
        self.conn.create_glyph_cursor(cursor, font, font, glyph, glyph + 1, 0, 0, 0, 0xffff, 0xffff, 0xffff)?;
        let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION;
        self.conn.change_active_pointer_grab(cursor, time, mask)?;
        // The server keeps the cursor alive while the grab uses it.
        self.conn.free_cursor(cursor)?;
        self.conn.close_font(font)?;
        Ok(())
    }

    fn set_cursor(&mut self) -> R<()> {
        let font = self.conn.generate_id()?;
        self.conn.open_font(font, b"cursor")?;
        // XC_left_ptr, XC_sb_h_double_arrow, XC_sb_v_double_arrow
        for (i, glyph) in [68u16, 108, 116].into_iter().enumerate() {
            let cursor = self.conn.generate_id()?;
            self.conn.create_glyph_cursor(cursor, font, font, glyph, glyph + 1, 0, 0, 0, 0xffff, 0xffff, 0xffff)?;
            self.cursors[i] = cursor;
        }
        self.conn.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().cursor(self.cursors[CURSOR_NORMAL]))?;
        self.conn.close_font(font)?;
        Ok(())
    }

    /// Outer geometry of the tiled windows shown on screen `si`.
    fn tiled_rects(&self, si: usize) -> Vec<(Window, Rect)> {
        let g = &self.groups[self.screens[si].group];
        g.windows
            .iter()
            .filter_map(|&w| {
                let c = self.clients.get(&w).filter(|c| c.is_tiled())?;
                let (r, b) = c.geom.filter(|&(_, b)| b != u32::MAX)?;
                Some((w, Rect::new(r.x, r.y, r.w + 2 * b, r.h + 2 * b)))
            })
            .collect()
    }

    /// The draggable border under the pointer, if it is in a gap.
    fn border_under(&self, x: i32, y: i32) -> Option<(usize, (Window, Window, bool, i32))> {
        let si = self.screen_at(x, y)?;
        let g = &self.groups[self.screens[si].group];
        if !g.layouts[g.layout].draggable_borders() {
            return None;
        }
        border_at(&self.tiled_rects(si), x, y).map(|hit| (si, hit))
    }

    /// Shows ↔/↕ on the root window while the pointer is over a draggable gap.
    fn update_root_cursor(&mut self, x: i32, y: i32, over_root: bool) -> R<()> {
        let want = match self.border_under(x, y).filter(|_| over_root) {
            Some((_, (_, _, true, _))) => CURSOR_H_RESIZE,
            Some(_) => CURSOR_V_RESIZE,
            None => CURSOR_NORMAL,
        };
        if want != self.root_cursor && self.cursors[want] != NONE {
            self.root_cursor = want;
            self.conn.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().cursor(self.cursors[want]))?;
        }
        Ok(())
    }

    /// Starts moving a tiled border when the gap under (x, y) is pressed.
    fn start_border_drag(&mut self, x: i32, y: i32, time: Timestamp) -> R<bool> {
        let Some((si, (a, b, vertical, mid))) = self.border_under(x, y) else { return Ok(false) };
        let cursor = self.cursors[if vertical { CURSOR_H_RESIZE } else { CURSOR_V_RESIZE }];
        let mask = EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION | EventMask::POINTER_MOTION;
        let grab = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, NONE, cursor, time)?.reply()?;
        if grab.status != GrabStatus::SUCCESS {
            return Ok(false);
        }
        self.current_screen = si;
        self.border_drag = Some(BorderDrag { screen: si, a, b, vertical, ptr: if vertical { x } else { y }, start: mid });
        Ok(true)
    }

    fn border_drag_motion(&mut self, x: i32, y: i32) -> R<()> {
        let Some(d) = &self.border_drag else { return Ok(()) };
        let pos = d.start + if d.vertical { x } else { y } - d.ptr;
        let (si, a, b, vertical) = (d.screen, d.a, d.b, d.vertical);
        let gi = self.screens[si].group;
        let area = self.usable_area(si);
        let tiled: Vec<Window> = self.groups[gi].windows.iter().copied().filter(|w| self.clients.get(w).is_some_and(|c| c.is_tiled())).collect();
        let g = &mut self.groups[gi];
        let li = g.layout;
        if g.layouts[li].move_border(&tiled, area, a, b, vertical, pos) {
            self.layout_screen(si)?;
        }
        Ok(())
    }

    fn build_groups(&mut self, old: Option<Vec<Group>>) {
        let margin = self.cfg.general.margin;
        let layouts: Vec<Box<dyn Layout>> =
            self.cfg.layouts.iter().filter_map(|l| layout::from_spec(l, margin)).collect();
        let mut groups: Vec<Group> = self
            .cfg
            .groups
            .iter()
            .map(|g| Group {
                name: g.name.clone(),
                label: g.label.clone().unwrap_or_else(|| g.name.clone()),
                layouts: layouts.iter().map(|l| l.clone_box()).collect(),
                layout: g
                    .layout
                    .as_ref()
                    .and_then(|n| layouts.iter().position(|l| l.name() == layout::from_spec(&crate::config::LayoutSpec { name: n.clone(), ..Default::default() }, 0).map(|x| x.name()).unwrap_or("")))
                    .unwrap_or(0),
                windows: Vec::new(),
                focus: None,
                history: Vec::new(),
                screen: None,
                spawn: g.spawn.clone(),
                spawned: false,
            })
            .collect();
        if groups.is_empty() {
            groups.push(Group {
                name: "1".into(),
                label: "1".into(),
                layouts,
                layout: 0,
                windows: vec![],
                focus: None,
                history: vec![],
                screen: None,
                spawn: vec![],
                spawned: false,
            });
        }
        // Carry windows over on reload.
        if let Some(old) = old {
            for og in old {
                let ni = groups.iter().position(|g| g.name == og.name).unwrap_or(0);
                for w in og.windows {
                    groups[ni].windows.push(w);
                    if let Some(c) = self.clients.get_mut(&w) {
                        c.group = ni;
                    }
                }
                if groups[ni].focus.is_none() {
                    groups[ni].focus = og.focus;
                }
                groups[ni].history.extend(og.history);
                groups[ni].spawned |= og.spawned;
            }
        }
        self.groups = groups;
    }

    fn detect_screens(&mut self) -> R<()> {
        let mut rects: Vec<Rect> = Vec::new();
        if self.conn.extension_information(randr::X11_EXTENSION_NAME)?.is_some() {
            if let Ok(m) = self.conn.randr_get_monitors(self.root, true)?.reply() {
                rects = m.monitors.iter().map(|m| Rect::new(m.x as i32, m.y as i32, m.width as u32, m.height as u32)).collect();
            }
        }
        // Some setups (Xinerama, nested servers, TwinView) report a single
        // RandR monitor: trust whichever source sees more screens.
        if self.conn.extension_information(x11rb::protocol::xinerama::X11_EXTENSION_NAME)?.is_some() {
            if let Ok(s) = self.conn.xinerama_query_screens()?.reply() {
                let xin: Vec<Rect> =
                    s.screen_info.iter().map(|s| Rect::new(s.x_org as i32, s.y_org as i32, s.width as u32, s.height as u32)).collect();
                if xin.len() > rects.len() {
                    rects = xin;
                }
            }
        }
        if rects.is_empty() {
            let s = &self.conn.setup().roots[0];
            rects.push(Rect::new(0, 0, s.width_in_pixels as u32, s.height_in_pixels as u32));
        }
        rects.dedup();
        rects.sort_by_key(|r| (r.x, r.y));
        // Keep existing screen -> group assignments where possible.
        let old: Vec<usize> = self.screens.iter().map(|s| s.group).collect();
        for s in self.screens.iter_mut() {
            if let Some(b) = s.bar.take() {
                let _ = self.conn.destroy_window(b.win);
            }
        }
        for g in self.groups.iter_mut() {
            g.screen = None;
        }
        self.screens.clear();
        for (i, r) in rects.into_iter().enumerate() {
            let preferred = self.cfg.groups.iter().position(|g| g.screen == Some(i));
            let mut gi = old.get(i).copied().or(preferred).unwrap_or(i);
            if gi >= self.groups.len() || self.groups[gi].screen.is_some() {
                gi = (0..self.groups.len()).find(|&g| self.groups[g].screen.is_none()).unwrap_or(0);
            }
            self.groups[gi].screen = Some(i);
            self.screens.push(Screen { geom: r, group: gi, prev_group: gi, bar: None, bar_visible: true, last_stack: Vec::new() });
        }
        self.current_screen = self.current_screen.min(self.screens.len() - 1);
        log!("{} screen(s): {:?}", self.screens.len(), self.screens.iter().map(|s| s.geom).collect::<Vec<_>>());
        Ok(())
    }

    fn load_keymap(&mut self) -> R<()> {
        let s = self.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let r = self.conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        self.keymap = KeyMap { min, per: r.keysyms_per_keycode as usize, syms: r.keysyms };
        Ok(())
    }

    fn grab_bindings(&mut self) -> R<()> {
        self.conn.ungrab_key(Grab::ANY, self.root, ModMask::ANY)?;
        self.conn.ungrab_button(ButtonIndex::ANY, self.root, ModMask::ANY)?;
        self.keybinds.clear();
        for k in &self.cfg.keys {
            let (Ok((mods, sym)), Ok(cmd)) = (keys::parse_binding(&k.keys, self.modkey), Cmd::parse(&k.command)) else {
                continue;
            };
            self.keybinds.insert((mods, sym), cmd);
            let codes = if sym & keys::KEYCODE_FLAG != 0 { vec![(sym & 0xff) as u8] } else { self.keymap.keycodes(sym) };
            for code in codes {
                for extra in keys::IGNORED {
                    self.conn.grab_key(true, self.root, keys::to_modmask(mods | extra), code, GrabMode::ASYNC, GrabMode::ASYNC)?;
                }
            }
        }
        self.mousebinds.clear();
        for m in &self.cfg.mouse {
            if let Ok((mods, b)) = keys::parse_button(&m.button, self.modkey) {
                self.mousebinds.push((mods, b, m.action.clone()));
                for extra in keys::IGNORED {
                    self.conn.grab_button(
                        false,
                        self.root,
                        EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::BUTTON_MOTION,
                        GrabMode::ASYNC,
                        GrabMode::ASYNC,
                        NONE,
                        NONE,
                        ButtonIndex::from(b),
                        keys::to_modmask(mods | extra),
                    )?;
                }
            }
        }
        Ok(())
    }

    fn create_bars(&mut self) -> R<()> {
        let Some(bcfg) = self.cfg.bar.clone() else { return Ok(()) };
        for si in 0..self.screens.len() {
            if !bcfg.screens.is_empty() && !bcfg.screens.contains(&si) {
                continue;
            }
            let st = bcfg.style.clone();
            let g = self.screens[si].geom;
            let [mt, mr, mb, ml] = st.margin;
            let w = (g.w as i32 - ml - mr).max(1) as u32;
            let y = match st.position {
                BarPosition::Top => g.y + mt,
                BarPosition::Bottom => g.bottom() - st.height as i32 - mb,
            };
            let rect = Rect::new(g.x + ml, y, w, st.height);
            let win = self.conn.generate_id()?;
            let bg = st.background.unwrap_or(self.cfg.theme.bg);
            self.conn.create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                win,
                self.root,
                rect.x as i16,
                rect.y as i16,
                rect.w as u16,
                rect.h as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .background_pixel(bg.pixel())
                    .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS),
            )?;
            self.conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"spider-bar\0spider-bar\0")?;
            self.conn.change_property32(PropMode::REPLACE, win, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[self.atoms._NET_WM_WINDOW_TYPE_DOCK])?;
            let gc = self.conn.generate_id()?;
            self.conn.create_gc(gc, win, &CreateGCAux::new())?;
            let bar = Bar::new(st, self.cfg.theme.clone(), self.cfg.build_widgets(si));
            if self.screens[si].bar_visible {
                self.conn.map_window(win)?;
            }
            self.screens[si].bar = Some(BarWin { win, gc, bar, rect, shaped: false });
        }
        self.bars_dirty = true;
        Ok(())
    }

    fn destroy_bars(&mut self) -> R<()> {
        // The tray container may live inside a bar: take it out first.
        if let Some(t) = self.tray.as_mut() {
            t.detach(&self.conn)?;
        }
        for s in self.screens.iter_mut() {
            if let Some(b) = s.bar.take() {
                self.conn.free_gc(b.gc)?;
                self.conn.destroy_window(b.win)?;
            }
        }
        Ok(())
    }

    /// Manages windows that existed before Spider started (or a restart).
    fn scan_existing(&mut self) -> R<()> {
        let tree = self.conn.query_tree(self.root)?.reply()?;
        for w in tree.children {
            if w == self.check_win || self.is_bar(w) {
                continue;
            }
            let Ok(attr) = self.conn.get_window_attributes(w)?.reply() else { continue };
            // Hidden windows of a previous Spider (or another WM) are Iconic.
            let iconic = xutil::prop_u32s(&self.conn, w, self.atoms.WM_STATE).first() == Some(&3);
            if attr.override_redirect || (attr.map_state != MapState::VIEWABLE && !iconic) {
                continue;
            }
            self.manage(w, true)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Main loop
    // ------------------------------------------------------------------

    pub fn run(&mut self) -> R<()> {
        for cmd in self.cfg.autostart.clone() {
            spawn(&cmd);
        }
        if let Some(e) = self.startup_error.take() {
            self.notify("Spider: configuration error", &e, Urgency::Critical)?;
        }
        let xfd = self.conn.stream().as_raw_fd();
        let tick = Duration::from_millis(500);
        let mut next_bar_poll = Instant::now();
        install_signal_handlers();
        while self.running {
            if TERMINATE.load(std::sync::atomic::Ordering::Relaxed) {
                log!("signal received, exiting");
                break;
            }
            self.conn.flush()?;
            let mut timeout = next_bar_poll.saturating_duration_since(Instant::now());
            if self.bars_dirty {
                timeout = Duration::ZERO;
            }
            if let Some(d) = self.popups.next_deadline() {
                timeout = timeout.min(d.saturating_duration_since(Instant::now()));
            }
            if let Some(d) = self.var_expiry.values().min() {
                timeout = timeout.min(d.saturating_duration_since(Instant::now()));
            }
            let mut fds = vec![libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 }];
            if let Some(ipc) = &self.ipc {
                fds.push(libc::pollfd { fd: ipc.fd(), events: libc::POLLIN, revents: 0 });
            }
            unsafe {
                libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout.as_millis() as i32 + 1);
            }
            while let Some(ev) = self.conn.poll_for_event()? {
                if let Err(e) = self.handle_event(ev) {
                    debug!("event error: {e}");
                }
            }
            if fds.len() > 1 && fds[1].revents & libc::POLLIN != 0 {
                self.handle_ipc();
            }
            for ev in self.popups.tick(&self.conn) {
                self.popup_event(ev)?;
            }
            self.expire_vars();
            if Instant::now() >= next_bar_poll || self.bars_dirty {
                self.draw_bars()?;
                self.place_tray()?;
                // Polled twice per second, or sooner for animated widgets.
                let soonest = self.screens.iter().filter_map(|s| s.bar.as_ref()?.bar.next_poll()).min();
                next_bar_poll = Instant::now() + soonest.map_or(tick, |d| d.min(tick));
            }
        }
        self.shutdown()?;
        Ok(())
    }

    fn shutdown(&mut self) -> R<()> {
        // Leave every window mapped so the next WM (or a restart) finds them.
        let wins: Vec<Window> = self.clients.keys().copied().collect();
        let rw = self.conn.setup().roots[0].width_in_pixels as i16;
        for w in wins {
            // Bring parked (keep_rendered) windows back on screen, except for
            // a restart: the new instance parks them again without a flash.
            if !self.restart {
                if let Ok(g) = self.conn.get_geometry(w)?.reply() {
                    if g.x >= rw {
                        let s = self.screens[0].geom;
                        self.conn.configure_window(w, &ConfigureWindowAux::new().x(s.x).y(s.y))?;
                    }
                }
            }
            self.conn.map_window(w)?;
            self.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
        }
        self.popups.close_all(&self.conn).ok();
        self.destroy_bars()?;
        self.conn.destroy_window(self.check_win)?;
        self.conn.set_input_focus(InputFocus::POINTER_ROOT, x11rb::protocol::xproto::InputFocus::POINTER_ROOT, CURRENT_TIME)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Takes the tray selection when a bar has a `systray` widget (or when
    /// forced by the configuration / `toggle_systray`).
    fn start_tray(&mut self, on_demand: bool) {
        if self.tray.is_some() {
            return;
        }
        let wanted = self
            .cfg
            .systray
            .enabled
            .unwrap_or_else(|| on_demand || self.screens.iter().any(|s| s.bar.as_ref().is_some_and(|b| b.bar.has_widget("systray"))));
        if !wanted {
            return;
        }
        let bg = self.cfg.systray.background.unwrap_or(self.cfg.theme.bg);
        let screen = self.conn.setup().roots.iter().position(|r| r.root == self.root).unwrap_or(0);
        self.tray = crate::tray::Tray::new(&self.conn, screen, self.cfg.systray.clone(), bg);
        self.bars_dirty = true;
    }

    /// Puts the tray container over the `systray` widget of the first bar
    /// that has one.
    fn place_tray(&mut self) -> R<()> {
        let Some(t) = self.tray.as_mut() else { return Ok(()) };
        if t.place == crate::tray::Place::Popup {
            return Ok(());
        }
        let target = self.screens.iter().filter(|s| s.bar_visible).find_map(|s| {
            let b = s.bar.as_ref()?;
            let (x, _) = b.bar.span_of("systray")?;
            Some((b.win, x as i32, b.rect.h, b.bar.style.background.unwrap_or(b.bar.theme.bg)))
        });
        match target {
            Some((win, x, h, bg)) => t.place_in_bar(&self.conn, win, x, 0, h, bg)?,
            None => t.detach(&self.conn)?,
        }
        Ok(())
    }

    fn handle_event(&mut self, ev: Event) -> R<()> {
        if let Some(t) = self.tray.as_mut() {
            if let Some(changed) = t.handle(&self.conn, &ev) {
                if changed {
                    self.bars_dirty = true;
                }
                return Ok(());
            }
        }
        if let Some(evs) = self.popups.handle_event(&self.conn, &ev) {
            for e in evs {
                self.popup_event(e)?;
            }
            return Ok(());
        }
        match ev {
            Event::MapRequest(e) => self.on_map_request(e.window)?,
            Event::ConfigureRequest(e) => self.on_configure_request(e)?,
            Event::UnmapNotify(e) => {
                if let Some(c) = self.clients.get_mut(&e.window) {
                    if c.ignore_unmaps > 0 {
                        c.ignore_unmaps -= 1;
                    } else {
                        self.unmanage(e.window, false)?;
                    }
                }
            }
            Event::DestroyNotify(e) => {
                if self.clients.contains_key(&e.window) {
                    self.unmanage(e.window, true)?;
                } else if self.docks.remove(&e.window).is_some() {
                    self.refresh()?;
                }
            }
            Event::EnterNotify(e) => self.on_enter(e)?,
            Event::MotionNotify(e) => self.on_motion(e)?,
            Event::ButtonPress(e) => self.on_button_press(e)?,
            Event::ButtonRelease(e) => {
                if let Some(d) = self.drag.take() {
                    self.finish_drag(d.win)?;
                }
                if self.border_drag.take().is_some() {
                    self.conn.ungrab_pointer(e.time)?;
                    self.root_cursor = usize::MAX;
                    self.update_root_cursor(e.root_x as i32, e.root_y as i32, e.child == NONE)?;
                }
            }
            Event::KeyPress(e) => self.on_key(e)?,
            Event::MappingNotify(_) => {
                self.load_keymap()?;
                self.grab_bindings()?;
            }
            Event::PropertyNotify(e) => self.on_property(e)?,
            Event::ClientMessage(e) => self.on_client_message(e)?,
            Event::Expose(e) if e.count == 0 => {
                if let Some(si) = self.screens.iter().position(|s| s.bar.as_ref().is_some_and(|b| b.win == e.window)) {
                    self.blit_bar(si)?;
                }
            }
            Event::RandrScreenChangeNotify(_) => {
                self.destroy_bars()?;
                self.detect_screens()?;
                self.create_bars()?;
                self.refresh()?;
            }
            Event::Error(e) => debug!("X error: {e:?}"),
            _ => {}
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Managing windows
    // ------------------------------------------------------------------

    fn is_bar(&self, w: Window) -> bool {
        self.screens.iter().any(|s| s.bar.as_ref().is_some_and(|b| b.win == w))
    }

    fn on_map_request(&mut self, w: Window) -> R<()> {
        if let Some(c) = self.clients.get_mut(&w) {
            // A minimized/hidden client asked to be shown again.
            c.minimized = false;
            let g = c.group;
            if g != SCRATCH {
                self.groups[g].focus = Some(w);
            }
            return self.refresh();
        }
        self.manage(w, false)
    }

    fn manage(&mut self, w: Window, startup: bool) -> R<()> {
        let attr = self.conn.get_window_attributes(w)?.reply()?;
        if attr.override_redirect {
            return Ok(());
        }
        let a = &self.atoms;
        let wtype = xutil::window_type(&self.conn, a, w);
        if wtype == "dock" || wtype == "desktop" {
            // External bars and desktop windows are not tiled.
            self.conn.map_window(w)?;
            if wtype == "desktop" {
                self.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW))?;
            } else {
                self.docks.insert(w, xutil::strut(&self.conn, a, w).unwrap_or([0; 4]));
                self.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY))?;
            }
            return self.refresh();
        }
        let geo = self.conn.get_geometry(w)?.reply()?;
        let title = xutil::title(&self.conn, a, w);
        let (instance, class) = xutil::class(&self.conn, w);
        let (urgent, accepts_input) = xutil::wm_hints(&self.conn, w);
        let (can_delete, take_focus) = xutil::protocols(&self.conn, a, w);
        let transient = xutil::transient_for(&self.conn, w);
        let state = xutil::prop_u32s(&self.conn, w, a._NET_WM_STATE);
        let fullscreen = self.cfg.general.auto_fullscreen && state.contains(&a._NET_WM_STATE_FULLSCREEN);
        let mut sticky = state.contains(&a._NET_WM_STATE_STICKY);
        let mut floating = matches!(wtype, "dialog" | "utility" | "splash" | "toolbar" | "menu" | "notification")
            || transient.is_some()
            || xutil::fixed_size(&self.conn, w);

        // Target group: rules > group matches > parent > restart hint > current.
        let mut group = self.screens[self.current_screen].group;
        if let Some(p) = transient.and_then(|t| self.clients.get(&t)) {
            if p.group != SCRATCH {
                group = p.group;
            }
        }
        if startup {
            if let Some(&d) = xutil::prop_u32s(&self.conn, w, a._NET_WM_DESKTOP).first() {
                if (d as usize) < self.groups.len() {
                    group = d as usize;
                }
            }
        }
        for (gi, g) in self.cfg.groups.iter().enumerate() {
            if g.matches.iter().any(|m| m.matches(&class, &instance, &title, wtype)) && gi < self.groups.len() {
                group = gi;
            }
        }
        let mut float_geom = Rect::new(geo.x as i32, geo.y as i32, geo.width.max(50) as u32, geo.height.max(50) as u32);
        let mut center = floating && (geo.x == 0 && geo.y == 0);
        let mut fullscreen = fullscreen;
        for r in &self.cfg.rules {
            if !r.matcher.matches(&class, &instance, &title, wtype) {
                continue;
            }
            if let Some(f) = r.floating {
                floating = f;
            }
            if let Some(f) = r.fullscreen {
                fullscreen = f;
            }
            if let Some(gn) = &r.group {
                if let Some(gi) = self.groups.iter().position(|g| &g.name == gn) {
                    group = gi;
                }
            }
            if let Some([sw, sh]) = r.size {
                float_geom.w = sw;
                float_geom.h = sh;
            }
            if r.center == Some(true) {
                center = true;
            }
            if let Some(s) = r.sticky {
                sticky = s;
            }
        }
        // Pinned windows float.
        floating |= sticky;
        // Scratchpad?
        let scratch = self
            .pending_scratch
            .iter()
            .position(|n| {
                self.cfg.scratchpads.iter().any(|s| &s.name == n && (s.class.eq_ignore_ascii_case(&class) || s.class.eq_ignore_ascii_case(&instance)))
            })
            .map(|i| self.pending_scratch.remove(i));

        let screen_geom = self.groups[group].screen.map(|s| self.screens[s].geom).unwrap_or(self.screens[self.current_screen].geom);
        if center || float_geom.intersection_area(&screen_geom) == 0 {
            let c = screen_geom.centered(float_geom.w.min(screen_geom.w), float_geom.h.min(screen_geom.h));
            float_geom.x = c.x;
            float_geom.y = c.y;
        }

        self.conn.change_window_attributes(
            w,
            &ChangeWindowAttributesAux::new().event_mask(EventMask::ENTER_WINDOW | EventMask::PROPERTY_CHANGE | EventMask::FOCUS_CHANGE),
        )?;
        // Click-to-focus: synchronous grab, replayed to the client.
        self.conn.grab_button(false, w, EventMask::BUTTON_PRESS, GrabMode::SYNC, GrabMode::ASYNC, NONE, NONE, ButtonIndex::ANY, ModMask::ANY)?;

        let keep_rendered = self.wants_keep_rendered(&class, &instance, &title, wtype);
        let client = Client {
            win: w,
            title,
            class,
            instance,
            wtype: wtype.into(),
            group,
            floating,
            fullscreen,
            maximized: false,
            minimized: false,
            urgent,
            sticky,
            float_geom,
            geom: None,
            mapped: false,
            ignore_unmaps: 0,
            accepts_input,
            take_focus,
            can_delete,
            scratch: None,
            border_pixel: 0,
            keep_rendered,
        };
        debug!("manage {w:#x} '{}' class={} group={} floating={floating}", client.title, client.class, self.groups[group].name);
        self.clients.insert(w, client);
        if attr.map_state == MapState::VIEWABLE {
            // Already mapped before we started.
            if let Some(c) = self.clients.get_mut(&w) {
                c.mapped = true;
            }
        }
        self.float_stack.push(w);
        if let Some(name) = scratch {
            self.clients.get_mut(&w).unwrap().scratch = Some(name);
            self.show_scratch(w)?;
            return self.refresh();
        }
        // Insert after the focused window (MonadTall style).
        let g = &mut self.groups[group];
        let pos = g.focus.and_then(|f| g.windows.iter().position(|&x| x == f)).map(|p| p + 1).unwrap_or(g.windows.len());
        g.windows.insert(pos, w);
        self.set_desktop_prop(w, group)?;
        let steal = self.cfg.general.focus_on_window_activation == Activation::Focus;
        if self.groups[group].screen == Some(self.current_screen) || (steal && self.groups[group].screen.is_some()) {
            self.focus_window(w);
        } else if self.groups[group].screen.is_some() {
            // Shown on another screen: focused there, but the user stays
            // on their screen.
            self.set_group_focus(w);
        } else {
            let g = &mut self.groups[group];
            g.focus.get_or_insert(w);
            if urgent {
                self.bars_dirty = true;
            }
        }
        self.refresh()
    }

    fn unmanage(&mut self, w: Window, destroyed: bool) -> R<()> {
        let Some(c) = self.clients.remove(&w) else { return Ok(()) };
        debug!("unmanage {w:#x} '{}'", c.title);
        if !destroyed {
            let _ = self.conn.change_property32(PropMode::REPLACE, w, self.atoms.WM_STATE, self.atoms.WM_STATE, &[0, 0]);
            let _ = self.conn.ungrab_button(ButtonIndex::ANY, w, ModMask::ANY);
        }
        self.float_stack.retain(|&x| x != w);
        if self.x_focus == Some(w) {
            self.x_focus = None;
        }
        if let Some(d) = &self.drag {
            if d.win == w {
                self.drag = None;
            }
        }
        if c.group != SCRATCH {
            self.remove_from_group(w, c.group);
        }
        self.refresh()
    }

    fn remove_from_group(&mut self, w: Window, gi: usize) {
        let g = &mut self.groups[gi];
        let idx = g.windows.iter().position(|&x| x == w);
        g.windows.retain(|&x| x != w);
        g.history.retain(|&x| x != w);
        if g.focus == Some(w) {
            // Last focused window, else the neighbour in layout order.
            g.focus = g.history.last().copied().or_else(|| {
                idx.and_then(|i| g.windows.get(i.saturating_sub(1)).or(g.windows.first()).copied())
            });
        }
    }

    fn add_to_group(&mut self, w: Window, gi: usize) {
        if let Some(c) = self.clients.get_mut(&w) {
            c.group = gi;
        }
        let g = &mut self.groups[gi];
        if !g.windows.contains(&w) {
            g.windows.push(w);
        }
        let _ = self.set_desktop_prop(w, gi);
    }

    fn set_desktop_prop(&self, w: Window, gi: usize) -> R<()> {
        // 0xFFFFFFFF = on all desktops (EWMH).
        let d = if self.clients.get(&w).is_some_and(|c| c.sticky) { u32::MAX } else { gi as u32 };
        self.conn.change_property32(PropMode::REPLACE, w, self.atoms._NET_WM_DESKTOP, AtomEnum::CARDINAL, &[d])?;
        Ok(())
    }

    /// Writes `_NET_WM_STATE` from the client's state.
    fn write_net_state(&self, w: Window) -> R<()> {
        let Some(c) = self.clients.get(&w) else { return Ok(()) };
        let a = &self.atoms;
        let v: Vec<u32> = [(c.fullscreen, a._NET_WM_STATE_FULLSCREEN), (c.sticky, a._NET_WM_STATE_STICKY)]
            .into_iter()
            .filter_map(|(on, atom)| on.then_some(atom))
            .collect();
        self.conn.change_property32(PropMode::REPLACE, w, a._NET_WM_STATE, AtomEnum::ATOM, &v)?;
        Ok(())
    }

    /// Pins (or unpins) a window on every group. A pinned window floats.
    fn set_sticky(&mut self, w: Window, on: bool) -> R<()> {
        let Some(c) = self.clients.get_mut(&w) else { return Ok(()) };
        if c.group == SCRATCH {
            return Ok(());
        }
        c.sticky = on;
        if on {
            if !c.floating {
                c.floating = true;
                if let Some((r, _)) = c.geom.filter(|&(_, b)| b != u32::MAX) {
                    c.float_geom = r;
                }
            }
            c.maximized = false;
            self.float_stack.retain(|&x| x != w);
            self.float_stack.push(w);
        }
        let gi = c.group;
        self.write_net_state(w)?;
        self.set_desktop_prop(w, gi)
    }

    /// Pinned windows whose group got hidden move to the group now shown on
    /// their screen (the one under their centre).
    fn follow_sticky(&mut self) {
        let moves: Vec<(Window, usize, usize)> = self
            .clients
            .values()
            .filter(|c| c.sticky && c.group != SCRATCH && self.groups[c.group].screen.is_none())
            .map(|c| {
                let (cx, cy) = c.float_geom.center();
                let si = self.screen_at(cx, cy).unwrap_or(self.current_screen);
                (c.win, c.group, self.screens[si].group)
            })
            .collect();
        for (w, old, new) in moves {
            self.remove_from_group(w, old);
            self.add_to_group(w, new);
            self.groups[new].focus.get_or_insert(w);
        }
    }

    // ------------------------------------------------------------------
    // Pushing the model to X
    // ------------------------------------------------------------------

    /// Applies layout, visibility, stacking and focus for every screen.
    pub fn refresh(&mut self) -> R<()> {
        self.follow_sticky();
        // Hide windows of invisible groups and hidden scratchpads.
        let hidden: Vec<Window> = self
            .clients
            .values()
            .filter(|c| c.group == SCRATCH || self.groups[c.group].screen.is_none() || c.minimized)
            .map(|c| c.win)
            .collect();
        for w in hidden {
            self.hide(w)?;
        }
        for si in 0..self.screens.len() {
            self.layout_screen(si)?;
        }
        self.sync_focus()?;
        self.update_ewmh()?;
        self.bars_dirty = true;
        Ok(())
    }

    pub fn usable_area(&self, si: usize) -> Rect {
        let s = &self.screens[si];
        let g = s.geom;
        let (mut t, mut r, mut b, mut l) = (0i32, 0i32, 0i32, 0i32);
        if let (Some(bw), true) = (&s.bar, s.bar_visible) {
            let res = bw.bar.style.reserved() as i32;
            match bw.bar.style.position {
                BarPosition::Top => t += res,
                BarPosition::Bottom => b += res,
            }
        }
        let root = &self.conn.setup().roots[0];
        let (rw, rh) = (root.width_in_pixels as i32, root.height_in_pixels as i32);
        for st in self.docks.values() {
            let [sl, sr, stt, sb] = st.map(|v| v as i32);
            if stt > g.y {
                t = t.max(stt - g.y);
            }
            if sb > rh - g.bottom() {
                b = b.max(sb - (rh - g.bottom()));
            }
            if sl > g.x {
                l = l.max(sl - g.x);
            }
            if sr > rw - g.right() {
                r = r.max(sr - (rw - g.right()));
            }
        }
        g.shrink_sides(t, r, b, l)
    }

    fn layout_screen(&mut self, si: usize) -> R<()> {
        let gi = self.screens[si].group;
        let area = self.usable_area(si);
        let full = self.screens[si].geom;
        let bw = self.cfg.general.border_width;
        let wins = self.groups[gi].windows.clone();
        let focus = self.groups[gi].focus;
        let tiled: Vec<Window> = wins.iter().copied().filter(|w| self.clients.get(w).is_some_and(|c| c.is_tiled())).collect();
        let g = &mut self.groups[gi];
        let li = g.layout;
        let lay = &mut g.layouts[li];
        let smart = self.cfg.general.smart_gaps && tiled.len() == 1;
        let arr = lay.arrange_windows(&tiled, if smart { area.shrink(-lay.margin()) } else { area }, focus);
        for (i, &w) in tiled.iter().enumerate() {
            if arr.floating {
                let fg = self.clients[&w].float_geom;
                self.configure(w, fg, bw)?;
            } else {
                let r = arr.rects[i];
                let b = if smart { 0 } else { bw };
                let inner = Rect::new(r.x, r.y, (r.w as i32 - 2 * b as i32).max(1) as u32, (r.h as i32 - 2 * b as i32).max(1) as u32);
                self.configure(w, inner, b)?;
            }
        }
        // Floating, maximized and fullscreen windows.
        for &w in &wins {
            let c = &self.clients[&w];
            if c.minimized || c.is_tiled() {
                continue;
            }
            let (geom, b) = if c.fullscreen {
                (full, 0)
            } else if c.maximized {
                (Rect::new(area.x, area.y, area.w - 2 * bw, area.h - 2 * bw), bw)
            } else {
                (c.float_geom, bw)
            };
            self.configure(w, geom, b)?;
        }
        // Map first: a newly mapped window lands on top of the stack.
        let mut mapped_any = false;
        for &w in &wins {
            if !self.clients[&w].minimized {
                mapped_any |= self.show(w)?;
            }
        }
        // Stacking: tiled (focused on top for Max) < floating < maximized <
        // bar < fullscreen. Only sent to the server when the order changes.
        let mut stack: Vec<Window> = Vec::new();
        if arr.only_focused {
            if let Some(f) = focus.filter(|f| tiled.contains(f)) {
                stack.push(f);
            }
        }
        let order: Vec<Window> = self.float_stack.iter().copied().filter(|w| wins.contains(w)).collect();
        let level = |c: &Client| if c.fullscreen { 3 } else if c.maximized { 1 } else if !c.is_tiled() || arr.floating { 0 } else { 9 };
        for pass in [0, 1] {
            stack.extend(order.iter().filter(|w| !self.clients[*w].minimized && level(&self.clients[*w]) == pass));
        }
        // The bar stays above floating windows, but below fullscreen ones.
        if let Some(b) = &self.screens[si].bar {
            stack.push(b.win);
        }
        stack.extend(order.iter().filter(|w| !self.clients[*w].minimized && level(&self.clients[*w]) == 3));
        if mapped_any || stack != self.screens[si].last_stack {
            for &w in &stack {
                self.raise(w)?;
            }
            self.popups.raise_all(&self.conn)?;
            self.screens[si].last_stack = stack;
        }
        Ok(())
    }

    /// Moves/resizes a client; returns false when nothing changed.
    fn configure(&mut self, w: Window, r: Rect, border: u32) -> R<bool> {
        let Some(c) = self.clients.get_mut(&w) else { return Ok(false) };
        if c.geom == Some((r, border)) {
            return Ok(false);
        }
        c.geom = Some((r, border));
        self.conn.configure_window(
            w,
            &ConfigureWindowAux::new().x(r.x).y(r.y).width(r.w.max(1)).height(r.h.max(1)).border_width(border),
        )?;
        Ok(true)
    }

    fn raise(&self, w: Window) -> R<()> {
        self.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        Ok(())
    }

    /// Maps a client; returns true when it was not mapped yet.
    fn show(&mut self, w: Window) -> R<bool> {
        let c = self.clients.get_mut(&w).unwrap();
        if !c.mapped {
            c.mapped = true;
            self.conn.map_window(w)?;
            self.conn.change_property32(PropMode::REPLACE, w, self.atoms.WM_STATE, self.atoms.WM_STATE, &[1, 0])?;
            return Ok(true);
        }
        Ok(false)
    }

    fn hide(&mut self, w: Window) -> R<()> {
        if self.clients[&w].keep_rendered {
            return self.park(w);
        }
        let c = self.clients.get_mut(&w).unwrap();
        if c.mapped || c.geom.is_none() {
            if c.mapped {
                c.ignore_unmaps += 1;
                self.conn.unmap_window(w)?;
            }
            c.mapped = false;
            // Iconic: lets a restarted Spider find hidden windows again.
            c.geom = Some((Rect::default(), u32::MAX));
            self.conn.change_property32(PropMode::REPLACE, w, self.atoms.WM_STATE, self.atoms.WM_STATE, &[3, 0])?;
        }
        Ok(())
    }

    /// Hides a `keep_rendered` window without unmapping it: it stays mapped
    /// and in NormalState (an Iconic window is "minimized" for Wine, which
    /// then stops rendering), at its current size, beyond the right edge of
    /// the root window where neither the pointer nor the focus can reach it.
    fn park(&mut self, w: Window) -> R<()> {
        let (rw, bw) = (self.conn.setup().roots[0].width_in_pixels as i32, self.cfg.general.border_width);
        let c = &self.clients[&w];
        let (size, border) = match c.geom {
            Some((r, b)) if b != u32::MAX => ((r.w, r.h), b),
            _ => match self.conn.get_geometry(w)?.reply() {
                Ok(g) => ((g.width as u32, g.height as u32), g.border_width as u32),
                Err(_) => ((c.float_geom.w, c.float_geom.h), bw),
            },
        };
        let off = Rect::new(rw + 100, 0, size.0, size.1);
        if self.configure(w, off, border)? {
            // ICCCM 4.1.5: tell the client where it is (Wine tracks it).
            self.send_configure_notify(w, off, border)?;
        }
        let c = self.clients.get_mut(&w).unwrap();
        if !c.mapped {
            c.mapped = true;
            self.conn.map_window(w)?;
            self.conn.change_property32(PropMode::REPLACE, w, self.atoms.WM_STATE, self.atoms.WM_STATE, &[1, 0])?;
        }
        Ok(())
    }

    fn send_configure_notify(&self, w: Window, r: Rect, border: u32) -> R<()> {
        let ev = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            sequence: 0,
            event: w,
            window: w,
            above_sibling: NONE,
            x: r.x as i16,
            y: r.y as i16,
            width: r.w as u16,
            height: r.h as u16,
            border_width: border as u16,
            override_redirect: false,
        };
        self.conn.send_event(false, w, EventMask::STRUCTURE_NOTIFY, ev)?;
        Ok(())
    }

    /// `general.keep_rendered` (class or instance) or a matching rule.
    fn wants_keep_rendered(&self, class: &str, instance: &str, title: &str, wtype: &str) -> bool {
        let mut keep = self.cfg.general.keep_rendered.iter().any(|n| n.eq_ignore_ascii_case(class) || n.eq_ignore_ascii_case(instance));
        for r in &self.cfg.rules {
            if let Some(k) = r.keep_rendered.filter(|_| r.matcher.matches(class, instance, title, wtype)) {
                keep = k;
            }
        }
        keep
    }

    /// The window that should have the input focus.
    pub fn focused(&self) -> Option<Window> {
        let g = &self.groups[self.screens[self.current_screen].group];
        g.focus.filter(|f| self.clients.get(f).is_some_and(|c| !c.minimized && c.group != SCRATCH))
    }

    fn sync_focus(&mut self) -> R<()> {
        // Repair dangling focus in every visible group.
        for si in 0..self.screens.len() {
            let gi = self.screens[si].group;
            let ok = self.groups[gi].focus.is_some_and(|f| self.clients.get(&f).is_some_and(|c| !c.minimized && c.group == gi));
            if !ok {
                let g = &self.groups[gi];
                let cand = g
                    .history
                    .iter()
                    .rev()
                    .chain(g.windows.iter())
                    .copied()
                    .find(|w| self.clients.get(w).is_some_and(|c| !c.minimized));
                self.groups[gi].focus = cand;
            }
        }
        let want = self.focused();
        if want != self.x_focus {
            let old = self.x_focus;
            self.x_focus = want;
            match want {
                Some(w) => {
                    let c = &self.clients[&w];
                    if c.accepts_input {
                        self.conn.set_input_focus(InputFocus::POINTER_ROOT, w, CURRENT_TIME)?;
                    }
                    if c.take_focus {
                        self.send_protocol(w, self.atoms.WM_TAKE_FOCUS)?;
                    }
                    self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[w])?;
                    if let Some(c) = self.clients.get_mut(&w) {
                        c.urgent = false;
                    }
                }
                None => {
                    self.conn.set_input_focus(InputFocus::POINTER_ROOT, self.check_win, CURRENT_TIME)?;
                    self.conn.change_property32(PropMode::REPLACE, self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW, &[NONE])?;
                }
            }
            if let Some(o) = old {
                self.update_border(o)?;
            }
        }
        let all: Vec<Window> = self.clients.keys().copied().collect();
        for w in all {
            self.update_border(w)?;
        }
        Ok(())
    }

    fn update_border(&mut self, w: Window) -> R<()> {
        let focused = self.x_focus == Some(w);
        let g = &self.cfg.general;
        let Some(c) = self.clients.get_mut(&w) else { return Ok(()) };
        let color = if c.urgent {
            g.border_urgent
        } else if focused {
            g.border_focus
        } else if c.floating {
            g.border_floating.unwrap_or(g.border_normal)
        } else {
            g.border_normal
        };
        let px = color.pixel() | 0xff00_0000;
        if c.border_pixel != px {
            c.border_pixel = px;
            self.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().border_pixel(px))?;
        }
        Ok(())
    }

    /// Root properties for pagers and bars. Each write wakes every client
    /// watching the root window, so only changed values are sent.
    fn update_ewmh(&mut self) -> R<()> {
        let a = &self.atoms;
        let mut list: Vec<Window> = self.clients.keys().copied().collect();
        list.sort();
        let cur = self.screens[self.current_screen].group as u32;
        let n = self.groups.len() as u32;
        let names: Vec<u8> = self.groups.iter().flat_map(|g| g.name.bytes().chain(std::iter::once(0))).collect();
        let old = self.ewmh_cache.take().unwrap_or_default();
        if old.0 != list {
            self.conn.change_property32(PropMode::REPLACE, self.root, a._NET_CLIENT_LIST, AtomEnum::WINDOW, &list)?;
        }
        if old.1 != n || old.3.is_empty() {
            self.conn.change_property32(PropMode::REPLACE, self.root, a._NET_NUMBER_OF_DESKTOPS, AtomEnum::CARDINAL, &[n])?;
        }
        if old.2 != cur || old.3.is_empty() {
            self.conn.change_property32(PropMode::REPLACE, self.root, a._NET_CURRENT_DESKTOP, AtomEnum::CARDINAL, &[cur])?;
        }
        if old.3 != names {
            self.conn.change_property8(PropMode::REPLACE, self.root, a._NET_DESKTOP_NAMES, a.UTF8_STRING, &names)?;
        }
        self.ewmh_cache = Some((list, n, cur, names));
        Ok(())
    }

    fn send_protocol(&self, w: Window, proto: Atom) -> R<()> {
        let ev = ClientMessageEvent::new(32, w, self.atoms.WM_PROTOCOLS, [proto, CURRENT_TIME, 0, 0, 0]);
        self.conn.send_event(false, w, EventMask::NO_EVENT, ev)?;
        Ok(())
    }

    fn warp_to(&self, w: Window) -> R<()> {
        if let Some((r, _)) = self.clients.get(&w).and_then(|c| c.geom) {
            self.conn.warp_pointer(NONE, w, 0, 0, 0, 0, (r.w / 2) as i16, (r.h / 2) as i16)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Bars
    // ------------------------------------------------------------------

    pub fn wm_state(&self, si: usize) -> WmState {
        let gi = self.screens[si].group;
        let g = &self.groups[gi];
        WmState {
            groups: self
                .groups
                .iter()
                .map(|g| GroupInfo {
                    name: g.name.clone(),
                    label: g.label.clone(),
                    windows: g.windows.len(),
                    urgent: g.windows.iter().any(|w| self.clients.get(w).is_some_and(|c| c.urgent)),
                    screen: g.screen,
                })
                .collect(),
            vars: self.vars.clone(),
            current_group: gi,
            screen: si,
            screen_count: self.screens.len(),
            layout: g.layouts[g.layout].name().to_string(),
            focused_title: g.focus.and_then(|f| self.clients.get(&f)).map(|c| c.title.clone()).unwrap_or_default(),
            windows: g
                .windows
                .iter()
                .filter_map(|w| self.clients.get(w))
                .map(|c| WindowInfo {
                    id: c.win,
                    title: c.title.clone(),
                    class: c.class.clone(),
                    focused: g.focus == Some(c.win),
                    floating: c.floating,
                    urgent: c.urgent,
                })
                .collect(),
            chord: self.mode.clone(),
            tray_icons: self.tray.as_ref().map_or(0, |t| t.icons.len()),
            tray_icon_size: self.cfg.systray.icon_size,
            tray_padding: self.cfg.systray.padding,
        }
    }

    /// Polls the widgets and uploads only what changed: a clock tick or a
    /// GIF frame redraws and sends a single widget, not the whole bar.
    fn draw_bars(&mut self) -> R<()> {
        let state_changed = std::mem::take(&mut self.bars_dirty);
        for si in 0..self.screens.len() {
            if self.screens[si].bar.is_none() || !self.screens[si].bar_visible {
                continue;
            }
            let state = self.wm_state(si);
            let b = self.screens[si].bar.as_mut().unwrap();
            let changed = b.bar.poll(&state);
            if !changed && !state_changed && b.shaped {
                continue;
            }
            if state_changed {
                b.bar.mark_all_changed();
            }
            let damage = if b.shaped { b.bar.render_damage(b.rect.w, &state) } else { None };
            match damage {
                Some(spans) => {
                    let (win, gc, h) = (b.win, b.gc, b.rect.h);
                    for (x, w) in spans {
                        put_canvas_region(&self.conn, win, gc, self.depth, b.bar.canvas(), (x, 0, w, h), 0, 0)?;
                    }
                }
                None => {
                    if !b.shaped {
                        b.bar.render(b.rect.w, &state);
                        b.shaped = true;
                        if b.bar.style.radius > 0.0 {
                            shape_from_alpha(&self.conn, b.win, b.bar.canvas())?;
                        }
                    }
                    self.blit_bar(si)?;
                }
            }
        }
        Ok(())
    }

    fn blit_bar(&self, si: usize) -> R<()> {
        if let Some(b) = &self.screens[si].bar {
            put_canvas(&self.conn, b.win, b.gc, self.depth, b.bar.canvas(), 0, 0)?;
        }
        Ok(())
    }

    fn bar_click(&mut self, si: usize, x: i16, button: u8) -> R<()> {
        let state = self.wm_state(si);
        let b = self.screens[si].bar.as_mut().unwrap();
        let rect = b.rect;
        let Some((action, (sx, sw))) = b.bar.click(x as f32, button, &state) else { return Ok(()) };
        self.current_screen = si;
        match action {
            WidgetAction::Spawn(c) => spawn(&c),
            WidgetAction::Command(c) => self.run_str(&c),
            WidgetAction::Popup(p) => {
                let anchor = Rect::new(rect.x + sx as i32, rect.y, sw as u32, rect.h);
                let area = self.screens[si].geom;
                self.popups.toggle(&self.conn, *p, area, Some(anchor))?;
            }
        }
        self.bars_dirty = true;
        Ok(())
    }

    // ------------------------------------------------------------------
    // X event handlers
    // ------------------------------------------------------------------

    fn on_configure_request(&mut self, e: ConfigureRequestEvent) -> R<()> {
        let floating_layout = self.clients.get(&e.window).map(|c| {
            let g = c.group;
            g != SCRATCH && self.groups[g].layouts[self.groups[g].layout].name() == "floating"
        });
        if let Some(c) = self.clients.get_mut(&e.window) {
            let m = e.value_mask;
            if (c.floating || floating_layout == Some(true)) && !c.fullscreen && !c.maximized {
                if m.contains(ConfigWindow::X) {
                    c.float_geom.x = e.x as i32;
                }
                if m.contains(ConfigWindow::Y) {
                    c.float_geom.y = e.y as i32;
                }
                if m.contains(ConfigWindow::WIDTH) {
                    c.float_geom.w = e.width.max(1) as u32;
                }
                if m.contains(ConfigWindow::HEIGHT) {
                    c.float_geom.h = e.height.max(1) as u32;
                }
                return self.refresh();
            }
            // Tiled: tell the client where it really is.
            if let Some((r, b)) = c.geom.filter(|(_, b)| *b != u32::MAX) {
                self.send_configure_notify(e.window, r, b)?;
            }
            return Ok(());
        }
        // Unmanaged window: grant the request as is.
        let aux = ConfigureWindowAux::from_configure_request(&e);
        self.conn.configure_window(e.window, &aux)?;
        Ok(())
    }

    fn screen_at(&self, x: i32, y: i32) -> Option<usize> {
        self.screens.iter().position(|s| s.geom.contains(x, y))
    }

    fn on_enter(&mut self, e: EnterNotifyEvent) -> R<()> {
        if !self.cfg.general.focus_follows_mouse || e.mode != NotifyMode::NORMAL || e.detail == NotifyDetail::INFERIOR || self.drag.is_some() || self.border_drag.is_some() {
            return Ok(());
        }
        // Ignore enters caused by windows moving under a still pointer.
        let pos = (e.root_x, e.root_y);
        if pos == self.last_enter {
            return Ok(());
        }
        self.last_enter = pos;
        if let Some(c) = self.clients.get(&e.event) {
            if c.group != SCRATCH && self.groups[c.group].screen.is_some() && self.focused() != Some(e.event) {
                self.focus_window(e.event);
                self.refresh()?;
            }
        } else if e.event == self.root {
            if let Some(si) = self.screen_at(e.root_x as i32, e.root_y as i32) {
                if si != self.current_screen {
                    self.current_screen = si;
                    self.refresh()?;
                }
            }
        }
        Ok(())
    }

    fn on_motion(&mut self, e: MotionNotifyEvent) -> R<()> {
        if self.border_drag.is_some() {
            return self.border_drag_motion(e.root_x as i32, e.root_y as i32);
        }
        if let Some(d) = &self.drag {
            let (dx, dy) = (e.root_x as i32 - d.ptr.0, e.root_y as i32 - d.ptr.1);
            let s = d.start;
            let (w, kind) = (d.win, d.kind);
            if let Some(c) = self.clients.get_mut(&w) {
                c.float_geom = match kind {
                    DragKind::Move => Rect::new(s.x + dx, s.y + dy, s.w, s.h),
                    DragKind::Resize(ex, ey) => resized(s, (ex, ey), dx, dy),
                };
                let g = c.float_geom;
                let b = self.cfg.general.border_width;
                self.configure(w, g, b)?;
            }
            return Ok(());
        }
        if e.event == self.root {
            self.update_root_cursor(e.root_x as i32, e.root_y as i32, e.child == NONE)?;
            if let Some(si) = self.screen_at(e.root_x as i32, e.root_y as i32) {
                if si != self.current_screen {
                    self.current_screen = si;
                    self.refresh()?;
                }
            }
        }
        Ok(())
    }

    fn finish_drag(&mut self, w: Window) -> R<()> {
        // Moving a floating window onto another screen moves it to that group.
        if let Some(c) = self.clients.get(&w) {
            let (cx, cy) = c.float_geom.center();
            if let Some(si) = self.screen_at(cx, cy) {
                let target = self.screens[si].group;
                if target != c.group && c.group != SCRATCH {
                    let old = c.group;
                    self.remove_from_group(w, old);
                    self.add_to_group(w, target);
                    self.current_screen = si;
                    self.focus_window(w);
                }
            }
        }
        self.refresh()
    }

    fn on_button_press(&mut self, e: ButtonPressEvent) -> R<()> {
        // Bars
        if let Some(si) = self.screens.iter().position(|s| s.bar.as_ref().is_some_and(|b| b.win == e.event)) {
            return self.bar_click(si, e.event_x, e.detail);
        }
        let mods = u16::from(e.state) & keys::RELEVANT;
        if e.event == self.root {
            let target = if e.child != NONE && self.clients.contains_key(&e.child) { Some(e.child) } else { None };
            let bind = self.mousebinds.iter().find(|(m, b, _)| *m == mods && *b == e.detail).map(|x| x.2.clone());
            match (bind, target) {
                (Some(action), Some(w)) => {
                    self.focus_window(w);
                    match action.as_str() {
                        "move" | "resize" => {
                            let c = self.clients.get_mut(&w).unwrap();
                            if c.fullscreen {
                                return Ok(());
                            }
                            if !c.floating {
                                // Start floating at the current tiled geometry.
                                c.floating = true;
                                if let Some((r, _)) = c.geom {
                                    c.float_geom = r;
                                }
                            }
                            c.maximized = false;
                            let start = c.float_geom;
                            let (px, py) = (e.root_x as i32, e.root_y as i32);
                            let kind = if action == "move" {
                                DragKind::Move
                            } else {
                                let (ex, ey) = resize_edges(start, px, py);
                                DragKind::Resize(ex, ey)
                            };
                            self.float_stack.retain(|&x| x != w);
                            self.float_stack.push(w);
                            self.drag = Some(Drag { win: w, kind, ptr: (px, py), start });
                            let _ = self.set_drag_cursor(kind, e.time);
                            self.refresh()?;
                        }
                        cmd => {
                            self.refresh()?;
                            self.run_str(cmd);
                        }
                    }
                }
                (Some(action), None) if !matches!(action.as_str(), "move" | "resize") => self.run_str(&action),
                (None, None) if e.detail == 1 && e.child == NONE && self.start_border_drag(e.root_x as i32, e.root_y as i32, e.time)? => {}
                _ => {
                    if let Some(si) = self.screen_at(e.root_x as i32, e.root_y as i32) {
                        self.current_screen = si;
                        self.refresh()?;
                    }
                }
            }
            return Ok(());
        }
        if self.clients.contains_key(&e.event) {
            self.focus_window(e.event);
            if self.cfg.general.bring_front_click {
                self.float_stack.retain(|&x| x != e.event);
                self.float_stack.push(e.event);
            }
            self.refresh()?;
            self.conn.allow_events(Allow::REPLAY_POINTER, e.time)?;
        }
        Ok(())
    }

    fn on_key(&mut self, e: KeyPressEvent) -> R<()> {
        let sym = self.keymap.keysym(e.detail);
        let mods = u16::from(e.state) & keys::RELEVANT;
        // Try the unshifted keysym first, then the shifted one: on AZERTY the
        // "1" key produces "&", and `mod+1` still works.
        let shifted = self.keymap.level(e.detail, 1);
        let candidates = [sym, shifted, keys::KEYCODE_FLAG | e.detail as u32];
        let find = |binds: &HashMap<(u16, u32), Cmd>| {
            candidates.iter().filter(|&&s| s != 0).find_map(|s| binds.get(&(mods, *s)).cloned())
        };
        if self.mode.is_some() {
            if sym == 0xff1b {
                return self.exit_mode();
            }
            if let Some(cmd) = find(&self.mode_binds) {
                self.execute(cmd)?;
            }
            return Ok(());
        }
        if let Some(cmd) = find(&self.keybinds) {
            debug!("key {:#x}+{:#x} -> {cmd:?}", mods, sym);
            self.execute(cmd)?;
        }
        Ok(())
    }

    fn on_property(&mut self, e: PropertyNotifyEvent) -> R<()> {
        let a = &self.atoms;
        if self.docks.contains_key(&e.window) {
            if e.atom == a._NET_WM_STRUT_PARTIAL || e.atom == a._NET_WM_STRUT {
                let s = xutil::strut(&self.conn, a, e.window).unwrap_or([0; 4]);
                self.docks.insert(e.window, s);
                self.refresh()?;
            }
            return Ok(());
        }
        if !self.clients.contains_key(&e.window) {
            return Ok(());
        }
        if e.atom == a._NET_WM_NAME || e.atom == u32::from(AtomEnum::WM_NAME) {
            let t = xutil::title(&self.conn, a, e.window);
            self.clients.get_mut(&e.window).unwrap().title = t;
            self.bars_dirty = true;
        } else if e.atom == u32::from(AtomEnum::WM_HINTS) {
            let (urgent, input) = xutil::wm_hints(&self.conn, e.window);
            let focused = self.x_focus == Some(e.window);
            let c = self.clients.get_mut(&e.window).unwrap();
            c.urgent = urgent && !focused;
            c.accepts_input = input;
            self.update_border(e.window)?;
            self.bars_dirty = true;
        }
        Ok(())
    }

    fn on_client_message(&mut self, e: ClientMessageEvent) -> R<()> {
        let a = &self.atoms;
        let d = e.data.as_data32();
        if e.type_ == a._NET_ACTIVE_WINDOW && self.clients.contains_key(&e.window) {
            self.on_activation_request(e.window, d[0])?;
        } else if e.type_ == a._NET_WM_STATE && self.clients.contains_key(&e.window) {
            let (fs_atom, sticky_atom, attention_atom) = (a._NET_WM_STATE_FULLSCREEN, a._NET_WM_STATE_STICKY, a._NET_WM_STATE_DEMANDS_ATTENTION);
            for prop in [d[1], d[2]] {
                let c = self.clients.get_mut(&e.window).unwrap();
                let set = |cur: bool| match d[0] {
                    0 => false,
                    1 => true,
                    _ => !cur,
                };
                if prop == fs_atom && self.cfg.general.auto_fullscreen {
                    c.fullscreen = set(c.fullscreen);
                    self.write_net_state(e.window)?;
                } else if prop == sticky_atom {
                    let on = set(c.sticky);
                    self.set_sticky(e.window, on)?;
                } else if prop == attention_atom {
                    c.urgent = set(c.urgent) && self.x_focus != Some(e.window);
                }
            }
            self.refresh()?;
        } else if e.type_ == a._NET_CURRENT_DESKTOP {
            if let Some(g) = self.groups.get(d[0] as usize) {
                let name = g.name.clone();
                self.execute(Cmd::ToGroup(name))?;
            }
        } else if e.type_ == a._NET_CLOSE_WINDOW {
            self.kill(e.window)?;
        } else if e.type_ == a.WM_CHANGE_STATE && d[0] == 3 {
            if let Some(c) = self.clients.get_mut(&e.window) {
                c.minimized = true;
            }
            self.refresh()?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Commands
    // ------------------------------------------------------------------

    fn focus_window(&mut self, w: Window) {
        if let Some(si) = self.set_group_focus(w) {
            self.current_screen = si;
        }
    }

    /// Makes `w` its group's focused window without changing the focused
    /// screen; returns the screen showing that group.
    fn set_group_focus(&mut self, w: Window) -> Option<usize> {
        let gi = self.clients.get(&w)?.group;
        if gi == SCRATCH {
            return None;
        }
        let g = &mut self.groups[gi];
        g.focus = Some(w);
        g.history.retain(|&x| x != w);
        g.history.push(w);
        g.screen
    }

    /// `_NET_ACTIVE_WINDOW` from a client, following
    /// `general.focus_on_window_activation`. Pagers (source 2: rofi's
    /// window switcher…) act for the user and are always obeyed.
    fn on_activation_request(&mut self, w: Window, source: u32) -> R<()> {
        let Some(c) = self.clients.get(&w) else { return Ok(()) };
        let on_current = c.group == SCRATCH || self.groups[c.group].screen == Some(self.current_screen);
        let focus = source == 2
            || match self.cfg.general.focus_on_window_activation {
                Activation::Focus => true,
                Activation::Smart => on_current,
                Activation::Urgent | Activation::Never => false,
            };
        if focus {
            return self.activate(w);
        }
        if self.cfg.general.focus_on_window_activation != Activation::Never && self.x_focus != Some(w) {
            debug!("activation of {w:#x} refused: marked urgent");
            if let Some(c) = self.clients.get_mut(&w) {
                c.urgent = true;
            }
            self.bars_dirty = true;
            return self.refresh();
        }
        Ok(())
    }

    /// Brings a window into view (switching group if needed) and focuses it.
    fn activate(&mut self, w: Window) -> R<()> {
        let Some(c) = self.clients.get_mut(&w) else { return Ok(()) };
        c.minimized = false;
        let gi = c.group;
        if gi != SCRATCH && self.groups[gi].screen.is_none() {
            self.view_group(gi);
        }
        self.focus_window(w);
        self.float_stack.retain(|&x| x != w);
        self.float_stack.push(w);
        self.refresh()
    }

    fn kill(&mut self, w: Window) -> R<()> {
        let Some(c) = self.clients.get(&w) else { return Ok(()) };
        if c.can_delete {
            self.send_protocol(w, self.atoms.WM_DELETE_WINDOW)?;
        } else {
            self.conn.kill_client(w)?;
        }
        Ok(())
    }

    fn cur_group(&self) -> usize {
        self.screens[self.current_screen].group
    }

    /// Shows group `gi` on the current screen (swapping screens if it is
    /// already visible elsewhere, like Qtile).
    fn view_group(&mut self, gi: usize) {
        let cs = self.current_screen;
        let old = self.screens[cs].group;
        if old == gi {
            return;
        }
        if let Some(other) = self.groups[gi].screen {
            self.screens[other].group = old;
            self.groups[old].screen = Some(other);
        } else {
            self.groups[old].screen = None;
        }
        self.screens[cs].prev_group = old;
        self.screens[cs].group = gi;
        self.groups[gi].screen = Some(cs);
        if !self.groups[gi].spawned {
            self.groups[gi].spawned = true;
            for c in self.groups[gi].spawn.clone() {
                spawn(&c);
            }
        }
    }

    fn group_index(&self, name: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.name == name).or_else(|| {
            // Also accept 1-based indices.
            name.parse::<usize>().ok().filter(|&i| i >= 1 && i <= self.groups.len() && !self.groups.iter().any(|g| g.name == name)).map(|i| i - 1)
        })
    }

    fn cycle_focus(&mut self, delta: isize) {
        let gi = self.cur_group();
        let g = &self.groups[gi];
        let wins: Vec<Window> = g.windows.iter().copied().filter(|w| !self.clients[w].minimized).collect();
        if wins.is_empty() {
            return;
        }
        let cur = g.focus.and_then(|f| wins.iter().position(|&w| w == f)).unwrap_or(0) as isize;
        let next = wins[(cur + delta).rem_euclid(wins.len() as isize) as usize];
        self.focus_window(next);
        if self.clients[&next].floating {
            self.float_stack.retain(|&x| x != next);
            self.float_stack.push(next);
        }
    }

    fn shuffle(&mut self, delta: isize) {
        let gi = self.cur_group();
        let Some(f) = self.groups[gi].focus else { return };
        let g = &mut self.groups[gi];
        let Some(i) = g.windows.iter().position(|&w| w == f) else { return };
        let n = g.windows.len() as isize;
        let j = (i as isize + delta).rem_euclid(n) as usize;
        g.windows.swap(i, j);
    }

    /// Tiled windows of the current group, in layout order.
    fn tiled_windows(&self) -> Vec<Window> {
        let g = &self.groups[self.cur_group()];
        g.windows.iter().copied().filter(|w| self.clients[w].is_tiled()).collect()
    }

    /// Nearest visible window from the focused one in direction `d`, by
    /// geometry (works with every layout and with floating windows).
    fn neighbor(&self, d: Dir, only_tiled: bool) -> Option<Window> {
        let f = self.focused()?;
        let center = |w: &Window| {
            let c = self.clients.get(w)?;
            let (r, b) = c.geom?;
            Some(((r.x + r.w as i32 / 2 + b as i32) as f32, (r.y + r.h as i32 / 2 + b as i32) as f32))
        };
        let (fx, fy) = center(&f)?;
        let g = &self.groups[self.cur_group()];
        g.windows
            .iter()
            .filter(|&&w| w != f)
            .filter(|w| self.clients.get(w).is_some_and(|c| !c.minimized && (!only_tiled || c.is_tiled())))
            .filter_map(|w| {
                let (x, y) = center(w)?;
                let (along, across) = match d {
                    Dir::Left => (fx - x, (y - fy).abs()),
                    Dir::Right => (x - fx, (y - fy).abs()),
                    Dir::Up => (fy - y, (x - fx).abs()),
                    Dir::Down => (y - fy, (x - fx).abs()),
                };
                (along > 1.0).then_some((along + 2.0 * across, *w))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, w)| w)
    }

    fn enter_mode(&mut self, name: &str) -> R<()> {
        let Some(binds) = self.cfg.modes.get(name) else {
            return self.notify("Spider", &format!("unknown mode `{name}`"), Urgency::Normal);
        };
        self.mode_binds.clear();
        for k in binds {
            if let (Ok(b), Ok(c)) = (keys::parse_binding(&k.keys, self.modkey), Cmd::parse(&k.command)) {
                self.mode_binds.insert(b, c);
            }
        }
        self.conn.grab_keyboard(false, self.root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?;
        self.mode = Some(name.to_string());
        self.bars_dirty = true;
        Ok(())
    }

    fn exit_mode(&mut self) -> R<()> {
        if self.mode.take().is_some() {
            self.conn.ungrab_keyboard(CURRENT_TIME)?;
            self.bars_dirty = true;
        }
        Ok(())
    }

    fn show_scratch(&mut self, w: Window) -> R<()> {
        let gi = self.cur_group();
        let area = self.usable_area(self.current_screen);
        let name = self.clients[&w].scratch.clone().unwrap_or_default();
        let sc = self.cfg.scratchpads.iter().find(|s| s.name == name).cloned();
        let c = self.clients.get_mut(&w).unwrap();
        if c.group != SCRATCH {
            let old = c.group;
            self.remove_from_group(w, old);
        }
        let c = self.clients.get_mut(&w).unwrap();
        c.floating = true;
        c.minimized = false;
        if let Some(s) = sc {
            let (fw, fh) = ((area.w as f32 * s.width) as u32, (area.h as f32 * s.height) as u32);
            let x = s.x.map(|x| area.x + (area.w as f32 * x) as i32).unwrap_or(area.x + (area.w - fw) as i32 / 2);
            let y = s.y.map(|y| area.y + (area.h as f32 * y) as i32).unwrap_or(area.y + (area.h - fh) as i32 / 4);
            c.float_geom = Rect::new(x, y, fw, fh);
        }
        self.add_to_group(w, gi);
        self.float_stack.retain(|&x| x != w);
        self.float_stack.push(w);
        self.focus_window(w);
        Ok(())
    }

    fn toggle_scratchpad(&mut self, name: &str) -> R<()> {
        let existing = self.clients.values().find(|c| c.scratch.as_deref() == Some(name)).map(|c| (c.win, c.group));
        match existing {
            Some((w, g)) if g == self.cur_group() => {
                // Hide it.
                self.remove_from_group(w, g);
                self.clients.get_mut(&w).unwrap().group = SCRATCH;
            }
            Some((w, _)) => self.show_scratch(w)?,
            None => match self.cfg.scratchpads.iter().find(|s| s.name == name) {
                Some(s) => {
                    self.pending_scratch.push(s.name.clone());
                    spawn(&s.command);
                }
                None => return self.notify("Spider", &format!("unknown scratchpad `{name}`"), Urgency::Normal),
            },
        }
        self.refresh()
    }

    fn notify(&mut self, title: &str, body: &str, urgency: Urgency) -> R<()> {
        let n = Notification::new(title).body(body).urgency(urgency).timeout(Duration::from_secs(6));
        let area = self.usable_area(self.current_screen);
        self.popups.notify(&self.conn, &n, area)?;
        Ok(())
    }

    /// Shows a popup on the current screen.
    pub fn show_popup(&mut self, p: Popup) -> R<()> {
        let area = self.usable_area(self.current_screen);
        self.popups.toggle(&self.conn, p, area, None)?;
        Ok(())
    }

    fn popup_event(&mut self, ev: PopupEvent) -> R<()> {
        debug!("popup event {ev:?}");
        match ev {
            PopupEvent::Clicked { popup, id, command: None } if self.pending_asks.contains_key(&popup) => {
                let (mut s, labels) = self.pending_asks.remove(&popup).unwrap();
                let answer = id.parse::<usize>().ok().and_then(|i| labels.get(i).cloned());
                crate::ipc::reply(&mut s, &serde_json::json!({ "answer": answer }).to_string());
            }
            PopupEvent::Closed { popup } if self.pending_asks.contains_key(&popup) => {
                let (mut s, _) = self.pending_asks.remove(&popup).unwrap();
                crate::ipc::reply(&mut s, &serde_json::json!({ "answer": null }).to_string());
            }
            PopupEvent::Clicked { command: Some(c), .. }
            | PopupEvent::Slider { command: Some(c), .. }
            | PopupEvent::Command { command: c, .. } => self.run_str(&c),
            _ => {}
        }
        Ok(())
    }

    /// Parses and runs a command string, reporting errors as notifications.
    pub fn run_str(&mut self, s: &str) {
        match Cmd::parse(s) {
            Ok(c) => {
                if let Err(e) = self.execute(c) {
                    log!("command `{s}` failed: {e}");
                }
            }
            Err(e) => {
                log!("{e}");
                let _ = self.notify("Spider: bad command", &e, Urgency::Normal);
            }
        }
    }

    pub fn execute(&mut self, cmd: Cmd) -> R<()> {
        let focused = self.focused();
        match cmd {
            Cmd::Spawn(c) => spawn(&c),
            Cmd::Kill => {
                if let Some(w) = focused {
                    self.kill(w)?;
                }
            }
            Cmd::KillWindow(w) => self.kill(w)?,
            Cmd::FocusNext | Cmd::FocusPrev => {
                self.cycle_focus(if cmd == Cmd::FocusNext { 1 } else { -1 });
                self.refresh()?;
                if self.cfg.general.cursor_warp {
                    if let Some(w) = self.focused() {
                        self.warp_to(w)?;
                    }
                }
            }
            Cmd::FocusWindow(w) => self.activate(w)?,
            Cmd::FocusDir(d) => {
                if let Some(w) = self.neighbor(d, false) {
                    self.activate(w)?;
                    if self.cfg.general.cursor_warp {
                        self.warp_to(w)?;
                    }
                }
            }
            Cmd::ShuffleDir(d) => {
                let Some(f) = focused else { return Ok(()) };
                let tiled = self.tiled_windows();
                let gi = self.cur_group();
                let li = self.groups[gi].layout;
                let cmd = format!("shuffle_{}", d.name());
                if !self.groups[gi].layouts[li].window_command(&cmd, Some(f), &tiled) {
                    // Generic: swap places with the neighbour in that direction.
                    let Some(n) = self.neighbor(d, true) else { return Ok(()) };
                    let g = &mut self.groups[gi];
                    let (Some(i), Some(j)) = (g.windows.iter().position(|&w| w == f), g.windows.iter().position(|&w| w == n)) else {
                        return Ok(());
                    };
                    g.windows.swap(i, j);
                }
                self.refresh()?;
            }
            Cmd::FocusUrgent => {
                if let Some(w) = self.clients.values().find(|c| c.urgent).map(|c| c.win) {
                    self.activate(w)?;
                }
            }
            Cmd::ShuffleNext => {
                self.shuffle(1);
                self.refresh()?;
            }
            Cmd::ShufflePrev => {
                self.shuffle(-1);
                self.refresh()?;
            }
            Cmd::SwapMaster => {
                let gi = self.cur_group();
                if let Some(f) = focused {
                    let g = &mut self.groups[gi];
                    if let Some(i) = g.windows.iter().position(|&w| w == f) {
                        if i == 0 && g.windows.len() > 1 {
                            g.windows.swap(0, 1);
                            g.focus = Some(g.windows[0]);
                        } else {
                            g.windows.remove(i);
                            g.windows.insert(0, f);
                        }
                    }
                }
                self.refresh()?;
            }
            Cmd::NextLayout | Cmd::PrevLayout => {
                let gi = self.cur_group();
                let g = &mut self.groups[gi];
                let n = g.layouts.len();
                g.layout = if cmd == Cmd::NextLayout { (g.layout + 1) % n } else { (g.layout + n - 1) % n };
                self.refresh()?;
            }
            Cmd::SetLayout(name) => {
                let gi = self.cur_group();
                let g = &mut self.groups[gi];
                match g.layouts.iter().position(|l| l.name() == name) {
                    Some(i) => g.layout = i,
                    None => return self.notify("Spider", &format!("layout `{name}` is not configured"), Urgency::Normal),
                }
                self.refresh()?;
            }
            Cmd::Layout(c) => {
                let tiled = self.tiled_windows();
                let gi = self.cur_group();
                let g = &mut self.groups[gi];
                let li = g.layout;
                if g.layouts[li].window_command(&c, focused, &tiled) {
                    self.refresh()?;
                } else if let (Some(w), "grow" | "shrink") = (focused, c.as_str()) {
                    // Floating windows: grow/shrink by 40px.
                    let d = if c == "grow" { 40 } else { -40 };
                    self.execute(Cmd::FloatResize(d, d))?;
                    let _ = w;
                }
            }
            Cmd::ToggleFloating => {
                if let Some(w) = focused {
                    if self.clients[&w].sticky {
                        // Tiled windows can't be pinned.
                        self.set_sticky(w, false)?;
                    }
                    let c = self.clients.get_mut(&w).unwrap();
                    c.floating = !c.floating;
                    c.maximized = false;
                    if c.floating {
                        if let Some((r, _)) = c.geom {
                            c.float_geom = r;
                        }
                        self.float_stack.retain(|&x| x != w);
                        self.float_stack.push(w);
                    }
                    self.refresh()?;
                }
            }
            Cmd::ToggleFullscreen => {
                if let Some(w) = focused {
                    let c = self.clients.get_mut(&w).unwrap();
                    c.fullscreen = !c.fullscreen;
                    self.write_net_state(w)?;
                    self.refresh()?;
                }
            }
            Cmd::ToggleSticky => {
                if let Some(w) = focused {
                    let on = !self.clients[&w].sticky;
                    self.set_sticky(w, on)?;
                    self.refresh()?;
                }
            }
            Cmd::ToggleMaximize => {
                if let Some(w) = focused {
                    let c = self.clients.get_mut(&w).unwrap();
                    c.maximized = !c.maximized;
                    self.float_stack.retain(|&x| x != w);
                    self.float_stack.push(w);
                    self.refresh()?;
                }
            }
            Cmd::ToggleMinimize => {
                if let Some(w) = focused {
                    self.clients.get_mut(&w).unwrap().minimized = true;
                    self.refresh()?;
                }
            }
            Cmd::UnminimizeAll => {
                let gi = self.cur_group();
                for w in self.groups[gi].windows.clone() {
                    self.clients.get_mut(&w).unwrap().minimized = false;
                }
                self.refresh()?;
            }
            Cmd::FloatMove(dx, dy) | Cmd::FloatResize(dx, dy) => {
                if let Some(w) = focused {
                    let c = self.clients.get_mut(&w).unwrap();
                    if !c.floating {
                        c.floating = true;
                        if let Some((r, _)) = c.geom {
                            c.float_geom = r;
                        }
                    }
                    let g = &mut c.float_geom;
                    if matches!(cmd, Cmd::FloatMove(..)) {
                        g.x += dx;
                        g.y += dy;
                    } else {
                        g.w = (g.w as i32 + dx).max(40) as u32;
                        g.h = (g.h as i32 + dy).max(30) as u32;
                    }
                    self.refresh()?;
                }
            }
            Cmd::FloatCenter => {
                if let Some(w) = focused {
                    let area = self.usable_area(self.current_screen);
                    let c = self.clients.get_mut(&w).unwrap();
                    if !c.floating {
                        c.floating = true;
                        if let Some((r, _)) = c.geom {
                            c.float_geom = r;
                        }
                    }
                    let g = c.float_geom;
                    c.float_geom = area.centered(g.w.min(area.w), g.h.min(area.h));
                    self.refresh()?;
                }
            }
            Cmd::BringToFront => {
                if let Some(w) = focused {
                    self.float_stack.retain(|&x| x != w);
                    self.float_stack.push(w);
                    self.refresh()?;
                }
            }
            Cmd::ToGroup(name) => {
                if let Some(gi) = self.group_index(&name) {
                    self.view_group(gi);
                    self.refresh()?;
                }
            }
            Cmd::MoveToGroup(ref name) | Cmd::MoveAndFollow(ref name) => {
                let follow = matches!(cmd, Cmd::MoveAndFollow(_));
                if let (Some(w), Some(gi)) = (focused, self.group_index(name)) {
                    let old = self.clients[&w].group;
                    if old != gi {
                        // Sent somewhere on purpose: no longer pinned.
                        self.set_sticky(w, false)?;
                        self.remove_from_group(w, old);
                        self.add_to_group(w, gi);
                        self.groups[gi].focus = Some(w);
                        if let Some(sc) = self.clients[&w].scratch.clone() {
                            let _ = sc;
                            self.clients.get_mut(&w).unwrap().scratch = None;
                        }
                        if follow {
                            self.view_group(gi);
                            self.focus_window(w);
                        }
                        self.refresh()?;
                    }
                }
            }
            Cmd::NextGroup | Cmd::PrevGroup => {
                let n = self.groups.len();
                let cur = self.cur_group();
                let step = if cmd == Cmd::NextGroup { 1 } else { n - 1 };
                let mut gi = cur;
                for _ in 0..n {
                    gi = (gi + step) % n;
                    if self.groups[gi].screen.is_none() {
                        break;
                    }
                }
                self.view_group(gi);
                self.refresh()?;
            }
            Cmd::LastGroup => {
                let pg = self.screens[self.current_screen].prev_group;
                self.view_group(pg);
                self.refresh()?;
            }
            Cmd::ToScreen(i) => {
                if i < self.screens.len() {
                    self.current_screen = i;
                    self.refresh()?;
                    if let Some(w) = self.focused() {
                        self.warp_to(w)?;
                    } else {
                        let (x, y) = self.screens[i].geom.center();
                        self.conn.warp_pointer(NONE, self.root, 0, 0, 0, 0, x as i16, y as i16)?;
                    }
                }
            }
            Cmd::NextScreen => {
                let n = self.screens.len();
                self.execute(Cmd::ToScreen((self.current_screen + 1) % n))?;
            }
            Cmd::PrevScreen => {
                let n = self.screens.len();
                self.execute(Cmd::ToScreen((self.current_screen + n - 1) % n))?;
            }
            Cmd::MoveToScreen(i) => {
                if let (Some(w), true) = (focused, i < self.screens.len()) {
                    let name = self.groups[self.screens[i].group].name.clone();
                    self.execute(Cmd::MoveToGroup(name))?;
                    let _ = w;
                }
            }
            Cmd::ToggleScratchpad(name) => self.toggle_scratchpad(&name)?,
            Cmd::Menu(name) => {
                let Some(m) = self.cfg.menus.iter().find(|m| m.name == name).cloned() else {
                    return self.notify("Spider", &format!("unknown menu `{name}`"), Urgency::Normal);
                };
                let mut menu = Menu::new(&format!("menu-{name}")).theme(self.cfg.theme.clone()).pos(PopupPos::Center);
                if let Some(w) = m.width {
                    menu = menu.width(w);
                }
                if let Some(t) = &m.title {
                    menu = menu.title(t);
                }
                for e in &m.entries {
                    menu = if e.command.is_empty() { menu.separator() } else { menu.entry(&e.label, &e.command) };
                }
                self.show_popup(menu.build())?;
            }
            Cmd::Chord(name) => self.enter_mode(&name)?,
            Cmd::ChordExit => self.exit_mode()?,
            Cmd::ToggleBar => {
                let cs = self.current_screen;
                let s = &mut self.screens[cs];
                s.bar_visible = !s.bar_visible;
                if let Some(b) = &s.bar {
                    if s.bar_visible {
                        self.conn.map_window(b.win)?;
                    } else {
                        self.conn.unmap_window(b.win)?;
                    }
                }
                self.refresh()?;
            }
            Cmd::ToggleSystray => {
                self.start_tray(true);
                let area = self.usable_area(self.current_screen);
                match self.tray.as_mut() {
                    Some(t) => {
                        t.toggle_popup(&self.conn, area)?;
                        if t.place != crate::tray::Place::Popup {
                            self.place_tray()?;
                        }
                    }
                    None => self.notify("Spider", "Another system tray is already running", Urgency::Normal)?,
                }
            }
            Cmd::Notify(t, b) => self.notify(&t, &b, Urgency::Normal)?,
            Cmd::Popup(text) => {
                let p = Popup::new("message").theme(self.cfg.theme.clone()).width(360).pos(PopupPos::Center).text(&text).timeout(Duration::from_secs(5));
                self.show_popup(p)?;
            }
            Cmd::ClosePopups => self.popups.close_all(&self.conn)?,
            Cmd::Reload => self.reload()?,
            Cmd::Restart => {
                self.restart = true;
                self.running = false;
            }
            Cmd::Quit => self.running = false,
            Cmd::Chain(cmds) => {
                for c in cmds {
                    self.execute(c)?;
                }
            }
        }
        Ok(())
    }

    /// Reloads the configuration file without restarting.
    pub fn reload(&mut self) -> R<()> {
        let path = self.config_path.clone();
        let (cfg, err) = crate::config::Config::load(path.as_deref());
        if let Some(e) = err {
            log!("reload failed: {e}");
            return self.notify("Spider: configuration error", &e, Urgency::Critical);
        }
        // Keep Rust-provided widgets when the config came from code.
        let factory = self.cfg.widget_factory.clone();
        self.cfg = cfg;
        spider_extra::theme::set_current(self.cfg.theme.clone());
        if self.cfg.widget_factory.is_none() {
            self.cfg.widget_factory = factory;
        }
        self.modkey = keys::modmask(&self.cfg.general.modkey).unwrap_or(keys::MOD4);
        self.popups.theme = self.cfg.theme.clone();
        self.exit_mode()?;
        self.grab_bindings()?;
        let screens_groups: Vec<String> = self.screens.iter().map(|s| self.groups[s.group].name.clone()).collect();
        let old = std::mem::take(&mut self.groups);
        self.build_groups(Some(old));
        for (si, name) in screens_groups.iter().enumerate() {
            let gi = self.groups.iter().position(|g| &g.name == name).filter(|&g| self.groups[g].screen.is_none());
            let gi = gi.or_else(|| (0..self.groups.len()).find(|&g| self.groups[g].screen.is_none())).unwrap_or(0);
            self.screens[si].group = gi;
            self.screens[si].prev_group = gi;
            self.groups[gi].screen = Some(si);
        }
        let keep: Vec<(Window, bool)> =
            self.clients.values().map(|c| (c.win, self.wants_keep_rendered(&c.class, &c.instance, &c.title, &c.wtype))).collect();
        for (w, k) in keep {
            self.clients.get_mut(&w).unwrap().keep_rendered = k;
        }
        for c in self.clients.values_mut() {
            c.geom = None;
            c.border_pixel = 0;
        }
        self.destroy_bars()?;
        self.create_bars()?;
        if let Some(t) = self.tray.as_mut() {
            t.cfg = self.cfg.systray.clone();
        }
        self.start_tray(false);
        self.x_focus = None;
        self.refresh()?;
        self.notify("Spider", "Configuration reloaded", Urgency::Low)?;
        log!("configuration reloaded");
        Ok(())
    }

    // ------------------------------------------------------------------
    // IPC
    // ------------------------------------------------------------------

    fn handle_ipc(&mut self) {
        let Some(ipc) = self.ipc.as_ref() else { return };
        let reqs = ipc.accept_all();
        for (req, mut stream) in reqs {
            if let Some(json) = req.trim().strip_prefix("ask ") {
                // Answered later, when the user clicks (or closes the popup).
                if let Err(e) = self.ask(json, stream.try_clone()) {
                    crate::ipc::reply(&mut stream, &serde_json::json!({ "error": e }).to_string());
                }
                continue;
            }
            let reply = self.ipc_request(&req);
            crate::ipc::reply(&mut stream, &reply);
        }
    }

    /// `ask {"question": "…", "title": "…", "buttons": ["Yes", "No"],
    /// "timeout": 120, "position": "center"}`: a popup whose answer (the
    /// clicked label, or null) is sent back to the waiting IPC client.
    fn ask(&mut self, json: &str, stream: std::io::Result<std::os::unix::net::UnixStream>) -> Result<(), String> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Ask {
            question: String,
            title: Option<String>,
            #[serde(default)]
            buttons: Vec<String>,
            timeout: Option<f64>,
            position: Option<String>,
        }
        let a: Ask = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let stream = stream.map_err(|e| e.to_string())?;
        let labels = if a.buttons.is_empty() { vec!["OK".to_string()] } else { a.buttons };
        self.ask_seq += 1;
        let name = format!("ask-{}", self.ask_seq);
        // No keyboard grab: a stray Enter while typing must not answer.
        let mut p = Popup::new(name.clone()).theme(self.cfg.theme.clone()).width(420).keyboard(false);
        p.pos = a.position.as_deref().and_then(|s| s.parse::<PopupPos>().ok()).unwrap_or(PopupPos::Center);
        if let Some(t) = a.timeout.filter(|t| *t > 0.0) {
            p = p.timeout(Duration::from_secs_f64(t));
        }
        if let Some(t) = &a.title {
            p = p.title(t);
        }
        p = p.text(&a.question);
        let ids: Vec<String> = (0..labels.len()).map(|i| i.to_string()).collect();
        let b: Vec<(&str, &str)> = ids.iter().map(String::as_str).zip(labels.iter().map(String::as_str)).collect();
        p = p.buttons(&b);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        self.pending_asks.insert(name, (stream, labels));
        self.show_popup(p).map_err(|e| e.to_string())
    }

    /// `<name> [text]`: sets (or clears, without text) a var shown by `var`
    /// widgets, for `ttl` or until changed.
    fn set_var(&mut self, arg: &str, ttl: Option<Duration>) -> String {
        let (name, text) = arg.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((arg, ""));
        if name.is_empty() {
            return "error: set_var <name> [text]".into();
        }
        if text.is_empty() {
            self.vars.remove(name);
            self.var_expiry.remove(name);
        } else {
            self.vars.insert(name.to_string(), text.to_string());
            match ttl {
                Some(d) => self.var_expiry.insert(name.to_string(), Instant::now() + d),
                None => self.var_expiry.remove(name),
            };
        }
        self.bars_dirty = true;
        "ok".into()
    }

    fn expire_vars(&mut self) {
        if self.var_expiry.is_empty() {
            return;
        }
        let now = Instant::now();
        let gone: Vec<String> = self.var_expiry.iter().filter(|(_, t)| **t <= now).map(|(n, _)| n.clone()).collect();
        for n in gone {
            self.var_expiry.remove(&n);
            self.vars.remove(&n);
            self.bars_dirty = true;
        }
    }

    fn ipc_request(&mut self, req: &str) -> String {
        let req = req.trim();
        let (verb, arg) = req.split_once(' ').map(|(a, b)| (a, b.trim())).unwrap_or((req, ""));
        match verb {
            "state" => serde_json::to_string_pretty(&self.wm_state(self.current_screen)).unwrap_or_default(),
            "windows" => {
                let v: Vec<serde_json::Value> = self
                    .clients
                    .values()
                    .map(|c| {
                        serde_json::json!({
                            "id": c.win, "title": c.title, "class": c.class, "instance": c.instance,
                            "type": c.wtype, "floating": c.floating, "fullscreen": c.fullscreen,
                            "minimized": c.minimized, "urgent": c.urgent, "sticky": c.sticky,
                            "group": self.groups.get(c.group).map(|g| g.name.clone()),
                            "scratchpad": c.scratch,
                            "visible": c.group != SCRATCH && self.groups[c.group].screen.is_some() && !c.minimized,
                            "focused": self.x_focus == Some(c.win),
                            "keep_rendered": c.keep_rendered,
                            "geometry": c.geom.filter(|(_, b)| *b != u32::MAX).map(|(r, b)| serde_json::json!({"x": r.x, "y": r.y, "width": r.w, "height": r.h, "border": b})),
                        })
                    })
                    .collect();
                serde_json::to_string_pretty(&v).unwrap_or_default()
            }
            "screens" => {
                let v: Vec<serde_json::Value> = self
                    .screens
                    .iter()
                    .enumerate()
                    .map(|(i, s)| serde_json::json!({"index": i, "geometry": s.geom, "group": self.groups[s.group].name, "usable": self.usable_area(i)}))
                    .collect();
                serde_json::to_string_pretty(&v).unwrap_or_default()
            }
            "set_var" => self.set_var(arg, None),
            "set_var_for" => match arg.split_once(' ').map(|(s, rest)| (s.parse::<f64>(), rest.trim())) {
                Some((Ok(secs), rest)) if secs > 0.0 && secs.is_finite() => self.set_var(rest, Some(Duration::from_secs_f64(secs.min(86400.0)))),
                _ => "error: set_var_for <seconds> <name> [text]".into(),
            },
            "mcp-policy" => serde_json::to_string(&self.cfg.mcp).unwrap_or_default(),
            "keys" => {
                let mut v: Vec<String> = self.cfg.keys.iter().map(|k| format!("{:<28} {}", k.keys, k.command)).collect();
                v.sort();
                v.join("\n")
            }
            "popup-json" => match crate::ipc::PopupSpec::parse(arg) {
                Ok(spec) => {
                    let p = spec.build(&self.cfg.theme);
                    match self.show_popup(p) {
                        Ok(()) => "ok".into(),
                        Err(e) => format!("error: {e}"),
                    }
                }
                Err(e) => format!("error: {e}"),
            },
            _ => match Cmd::parse(req) {
                Ok(c) => match self.execute(c) {
                    Ok(()) => "ok".into(),
                    Err(e) => format!("error: {e}"),
                },
                Err(e) => format!("error: {e}"),
            },
        }
    }
}

static TERMINATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    TERMINATE.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// SIGTERM/SIGINT/SIGHUP end the main loop cleanly so hidden windows are
/// mapped back before exiting.
fn install_signal_handlers() {
    unsafe {
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(sig, on_signal as *const () as libc::sighandler_t);
        }
    }
}

/// Spawns a shell command, detached from Spider's process group.
pub fn spawn(cmd: &str) {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let r = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .process_group(0)
        .spawn();
    match r {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => log!("spawn `{cmd}` failed: {e}"),
    }
}

#[cfg(test)]
mod resize_tests {
    use super::*;

    const R: Rect = Rect { x: 100, y: 100, w: 300, h: 300 };

    #[test]
    fn edges_follow_pointer() {
        assert_eq!(resize_edges(R, 110, 110), (-1, -1));
        assert_eq!(resize_edges(R, 390, 110), (1, -1));
        assert_eq!(resize_edges(R, 110, 390), (-1, 1));
        assert_eq!(resize_edges(R, 390, 390), (1, 1));
        assert_eq!(resize_edges(R, 110, 250), (-1, 0));
        assert_eq!(resize_edges(R, 250, 110), (0, -1));
        assert_eq!(resize_edges(R, 390, 250), (1, 0));
        assert_eq!(resize_edges(R, 250, 390), (0, 1));
        // Centre: nearest corner.
        assert_eq!(resize_edges(R, 240, 240), (-1, -1));
        assert_eq!(resize_edges(R, 260, 260), (1, 1));
    }

    #[test]
    fn opposite_edges_stay_put() {
        // Top-left: drag up-left by 50, bottom-right corner stays at (400, 400).
        let r = resized(R, (-1, -1), -50, -50);
        assert_eq!((r.x, r.y, r.w, r.h), (50, 50, 350, 350));
        // Right edge only: height untouched.
        let r = resized(R, (1, 0), 20, 99);
        assert_eq!((r.x, r.y, r.w, r.h), (100, 100, 320, 300));
        // Shrinking past the minimum keeps the right/bottom edges fixed.
        let r = resized(R, (-1, -1), 1000, 1000);
        assert_eq!((r.x + r.w as i32, r.y + r.h as i32), (400, 400));
        assert_eq!((r.w, r.h), (MIN_FLOAT_W as u32, MIN_FLOAT_H as u32));
    }
}

#[cfg(test)]
mod border_tests {
    use super::*;

    #[test]
    fn gap_hit_test() {
        // Two columns with a 10 px gap, the right one split with a 10 px gap.
        let wins = [(1, Rect::new(0, 0, 495, 600)), (2, Rect::new(505, 0, 495, 295)), (3, Rect::new(505, 305, 495, 295))];
        assert_eq!(border_at(&wins, 500, 100), Some((1, 2, true, 500)));
        assert_eq!(border_at(&wins, 500, 400), Some((1, 3, true, 500)));
        assert_eq!(border_at(&wins, 700, 300), Some((2, 3, false, 300)));
        // Inside a window or in the outer margin: nothing.
        assert_eq!(border_at(&wins, 200, 300), None);
        assert_eq!(border_at(&wins, 1005, 300), None);
    }
}
