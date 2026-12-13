//! X11 property helpers and the atoms Spider uses.

use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_TAKE_FOCUS,
        WM_STATE,
        WM_CHANGE_STATE,
        UTF8_STRING,
        _NET_SUPPORTED,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_NAME,
        _NET_CLIENT_LIST,
        _NET_ACTIVE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_NUMBER_OF_DESKTOPS,
        _NET_DESKTOP_NAMES,
        _NET_WM_DESKTOP,
        _NET_CLOSE_WINDOW,
        _NET_WM_STATE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_DEMANDS_ATTENTION,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_STICKY,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_TOOLBAR,
        _NET_WM_WINDOW_TYPE_MENU,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_STRUT,
        _NET_WM_STRUT_PARTIAL,
    }
}

pub fn prop_bytes(conn: &RustConnection, win: Window, prop: u32) -> Option<Vec<u8>> {
    let r = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()?;
    (r.format == 8 && !r.value.is_empty()).then_some(r.value)
}

pub fn prop_u32s(conn: &RustConnection, win: Window, prop: u32) -> Vec<u32> {
    conn.get_property(false, win, prop, AtomEnum::ANY, 0, 1024)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect()))
        .unwrap_or_default()
}

pub fn title(conn: &RustConnection, atoms: &Atoms, win: Window) -> String {
    prop_bytes(conn, win, atoms._NET_WM_NAME)
        .or_else(|| prop_bytes(conn, win, AtomEnum::WM_NAME.into()))
        .map(|b| String::from_utf8_lossy(&b).trim_end_matches('\0').to_string())
        .unwrap_or_default()
}

/// (instance, class)
pub fn class(conn: &RustConnection, win: Window) -> (String, String) {
    let Some(b) = prop_bytes(conn, win, AtomEnum::WM_CLASS.into()) else { return Default::default() };
    let mut it = b.split(|&c| c == 0).map(|s| String::from_utf8_lossy(s).to_string());
    (it.next().unwrap_or_default(), it.next().unwrap_or_default())
}

pub fn window_type(conn: &RustConnection, a: &Atoms, win: Window) -> &'static str {
    for t in prop_u32s(conn, win, a._NET_WM_WINDOW_TYPE) {
        let name = match t {
            x if x == a._NET_WM_WINDOW_TYPE_DIALOG => "dialog",
            x if x == a._NET_WM_WINDOW_TYPE_UTILITY => "utility",
            x if x == a._NET_WM_WINDOW_TYPE_SPLASH => "splash",
            x if x == a._NET_WM_WINDOW_TYPE_DOCK => "dock",
            x if x == a._NET_WM_WINDOW_TYPE_TOOLBAR => "toolbar",
            x if x == a._NET_WM_WINDOW_TYPE_MENU => "menu",
            x if x == a._NET_WM_WINDOW_TYPE_NOTIFICATION => "notification",
            x if x == a._NET_WM_WINDOW_TYPE_DESKTOP => "desktop",
            x if x == a._NET_WM_WINDOW_TYPE_NORMAL => "normal",
            _ => continue,
        };
        return name;
    }
    "normal"
}

pub fn transient_for(conn: &RustConnection, win: Window) -> Option<Window> {
    prop_u32s(conn, win, AtomEnum::WM_TRANSIENT_FOR.into()).first().copied().filter(|&w| w != 0)
}

/// (urgent, accepts_input)
pub fn wm_hints(conn: &RustConnection, win: Window) -> (bool, bool) {
    let v = prop_u32s(conn, win, AtomEnum::WM_HINTS.into());
    let flags = v.first().copied().unwrap_or(0);
    let input = if flags & 1 != 0 { v.get(1).copied().unwrap_or(1) != 0 } else { true };
    (flags & 0x100 != 0, input)
}

/// True when min size == max size (fixed-size dialogs → floating).
pub fn fixed_size(conn: &RustConnection, win: Window) -> bool {
    let v = prop_u32s(conn, win, AtomEnum::WM_NORMAL_HINTS.into());
    if v.len() < 9 {
        return false;
    }
    let flags = v[0];
    flags & 16 != 0 && flags & 32 != 0 && v[5] == v[7] && v[6] == v[8] && v[5] > 0
}

/// (supports WM_DELETE_WINDOW, supports WM_TAKE_FOCUS)
pub fn protocols(conn: &RustConnection, a: &Atoms, win: Window) -> (bool, bool) {
    let p = prop_u32s(conn, win, a.WM_PROTOCOLS);
    (p.contains(&a.WM_DELETE_WINDOW), p.contains(&a.WM_TAKE_FOCUS))
}

/// [left, right, top, bottom] reserved by a dock (polybar, tint2…).
pub fn strut(conn: &RustConnection, a: &Atoms, win: Window) -> Option<[u32; 4]> {
    let v = prop_u32s(conn, win, a._NET_WM_STRUT_PARTIAL);
    let v = if v.len() >= 4 { v } else { prop_u32s(conn, win, a._NET_WM_STRUT) };
    (v.len() >= 4).then(|| [v[0], v[1], v[2], v[3]])
}
