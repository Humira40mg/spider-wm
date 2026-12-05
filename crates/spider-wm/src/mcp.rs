//! Model Context Protocol server (`spider-mcp`): lets AI agents such as
//! Claude Code see and drive Spider.
//!
//! It speaks MCP (JSON-RPC 2.0, one message per line on stdin/stdout) and
//! relays to the window manager over the IPC socket. Screenshots are taken
//! directly from the X server. What an agent may do is set by the `[mcp]`
//! section of the configuration (`McpCfg`), read from the running WM.
//!
//! ```bash
//! claude mcp add spiderWM -- spider-mcp
//! ```

use crate::command::Cmd;
use crate::config::McpCfg;
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const SERVER_NAME: &str = "spiderWM";
const DEFAULT_PROTOCOL: &str = "2025-06-18";
/// Longest edge of returned screenshots (larger images are downscaled).
const DEFAULT_MAX_SIZE: u32 = 1568;
/// How long `set_status` texts stay in the bar by default.
const DEFAULT_STATUS_SECONDS: f64 = 10.0;

const INSTRUCTIONS: &str = "SpiderWM (Spider Window Manager) is the user's tiling X11 window manager (Qtile-like). \
Windows live in groups (workspaces); each screen shows one group. \
Read the state (get_state, list_windows) before acting, and avoid stealing the user's focus unless asked. \
Use `ask` to get a decision from the user on their desktop, `notify` to report, \
and `set_status` to show what you are doing in their bar. \
`screenshot` can capture a window on a hidden group when a compositor runs and the window is keep_rendered.";

/// Runs the server until stdin is closed.
pub fn serve() -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg),
            Err(e) => Some(error_reply(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn error_reply(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// Handles one JSON-RPC message; `None` for notifications.
pub fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(name, &args) {
                Ok(content) => json!({"content": content}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => return Some(error_reply(id, -32601, &format!("method not found: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn tool(name: &str, description: &str, schema: Value, read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": schema,
        "annotations": {"readOnlyHint": read_only, "destructiveHint": false, "openWorldHint": false},
    })
}

fn no_args() -> Value {
    json!({"type": "object", "properties": {}})
}

pub fn tools() -> Vec<Value> {
    vec![
        tool(
            "get_state",
            "Screens, the group shown on each, the current layout, every group with its window count, and the focused window.",
            no_args(),
            true,
        ),
        tool(
            "list_windows",
            "Every managed window: id, title, WM_CLASS class/instance, group, visible, focused, floating, fullscreen, minimized, urgent, keep_rendered and geometry.",
            no_args(),
            true,
        ),
        tool(
            "run_command",
            "Runs Spider commands, several separated by ' ; '. Examples: 'focus_window <id>', 'to_group 3', \
             'move_to_group 2' (focused window), 'set_layout max', 'next_layout', 'toggle_floating', \
             'toggle_fullscreen', 'toggle_scratchpad term', 'focus_left'. `spawn <shell command>` only when the \
             user's config allows it; quit/restart/reload are refused.",
            json!({"type": "object", "properties": {"command": {"type": "string"}}, "required": ["command"]}),
            false,
        ),
        tool(
            "notify",
            "Shows a notification on the user's desktop.",
            json!({"type": "object", "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"}
            }, "required": ["title"]}),
            false,
        ),
        tool(
            "ask",
            "Asks the user a question in a popup on their desktop and waits for them to click a button. \
             Returns the clicked label, or that nobody answered (popup closed or timed out).",
            json!({"type": "object", "properties": {
                "question": {"type": "string"},
                "title": {"type": "string"},
                "buttons": {"type": "array", "items": {"type": "string"}, "description": "Button labels, default [\"OK\"]"},
                "timeout_seconds": {"type": "number", "description": "Default 300"},
                "position": {"type": "string", "enum": ["center", "top_right", "top_left", "bottom_right", "bottom_left"]}
            }, "required": ["question"]}),
            false,
        ),
        tool(
            "set_status",
            "Shows a short text in the user's bar (a `var` widget named `status`) to say what you are doing. \
             It disappears after `duration_seconds` (default 10; 0 keeps it until replaced or cleared). Empty text clears it.",
            json!({"type": "object", "properties": {
                "text": {"type": "string"},
                "duration_seconds": {"type": "number", "description": "Default 10; 0 = until replaced or cleared"}
            }, "required": ["text"]}),
            false,
        ),
        tool(
            "screenshot",
            "Captures a window (by id; windows on hidden groups too when a compositor such as picom runs and the \
             window is keep_rendered) or a whole screen. Windows whose class is excluded by the user's config are refused, \
             and blacked out on screen captures.",
            json!({"type": "object", "properties": {
                "window_id": {"type": "integer"},
                "screen": {"type": "integer", "description": "Screen index (default: 0) when no window_id is given"},
                "max_size": {"type": "integer", "description": "Longest edge in pixels, default 1568"}
            }}),
            true,
        ),
        tool(
            "wait_for_window",
            "Waits until a window matching `class` (class or instance, case-insensitive) and/or a `title` substring \
             is managed, e.g. after `spawn`. Returns that window.",
            json!({"type": "object", "properties": {
                "class": {"type": "string"},
                "title": {"type": "string"},
                "timeout_seconds": {"type": "number", "description": "Default 10"}
            }}),
            true,
        ),
    ]
}

fn text(t: impl Into<String>) -> Vec<Value> {
    vec![json!({"type": "text", "text": t.into()})]
}

fn str_arg<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(Value::as_str)
}

/// One IPC request, waiting at most `timeout` for the reply.
fn ipc(msg: &str, timeout: Duration) -> Result<String, String> {
    let mut s = UnixStream::connect(crate::ipc::socket_path()).map_err(|e| format!("Spider is not running ({e})"))?;
    s.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    s.write_all(msg.replace('\n', " ").as_bytes()).and_then(|_| s.write_all(b"\n")).map_err(|e| e.to_string())?;
    let mut out = String::new();
    s.read_to_string(&mut out).map_err(|e| format!("no reply from Spider: {e}"))?;
    let out = out.trim_end().to_string();
    match out.strip_prefix("error: ") {
        Some(e) => Err(e.to_string()),
        None => Ok(out),
    }
}

fn ipc_json(msg: &str) -> Result<Value, String> {
    serde_json::from_str(&ipc(msg, Duration::from_secs(5))?).map_err(|e| e.to_string())
}

fn policy() -> Result<McpCfg, String> {
    serde_json::from_str(&ipc("mcp-policy", Duration::from_secs(5))?).map_err(|e| e.to_string())
}

/// Why `command` is not allowed by `policy`, if it isn't.
pub fn check_command(command: &str, policy: &McpCfg) -> Result<(), String> {
    fn walk(c: &Cmd, p: &McpCfg) -> Result<(), String> {
        match c {
            Cmd::Chain(v) => v.iter().try_for_each(|c| walk(c, p)),
            Cmd::Spawn(_) if !p.allow_spawn => Err("`spawn` is disabled (set mcp.allow_spawn = true in the Spider config)".into()),
            Cmd::Spawn(_) => Ok(()),
            Cmd::Quit | Cmd::Restart | Cmd::Reload => Err("quit, restart and reload are not available to agents".into()),
            _ if !p.allow_commands => Err("window commands are disabled (mcp.allow_commands = false)".into()),
            _ => Ok(()),
        }
    }
    walk(&Cmd::parse(command)?, policy)
}

fn excluded(win: &Value, p: &McpCfg) -> bool {
    let class = win["class"].as_str().unwrap_or("");
    let instance = win["instance"].as_str().unwrap_or("");
    p.screenshot_exclude.iter().any(|x| x.eq_ignore_ascii_case(class) || x.eq_ignore_ascii_case(instance))
}

fn call(name: &str, args: &Value) -> Result<Vec<Value>, String> {
    match name {
        "get_state" => {
            let state = ipc_json("state")?;
            let screens = ipc_json("screens")?;
            let focused = ipc_json("windows")?.as_array().and_then(|v| v.iter().find(|w| w["focused"] == true).cloned());
            let groups: Vec<Value> = state["groups"]
                .as_array()
                .map(|g| g.iter().map(|g| json!({"name": g["name"], "windows": g["windows"], "screen": g["screen"], "urgent": g["urgent"]})).collect())
                .unwrap_or_default();
            let summary = json!({"screens": screens, "current_layout": state["layout"], "groups": groups, "focused_window": focused});
            Ok(text(serde_json::to_string_pretty(&summary).unwrap_or_default()))
        }
        "list_windows" => Ok(text(ipc("windows", Duration::from_secs(5))?)),
        "run_command" => {
            let command = str_arg(args, "command").ok_or("missing `command`")?;
            check_command(command, &policy()?)?;
            ipc(command, Duration::from_secs(5)).map(text)
        }
        "notify" => {
            let title = str_arg(args, "title").ok_or("missing `title`")?.replace('|', "/");
            let body = str_arg(args, "body").unwrap_or("");
            ipc(&format!("notify {title}|{body}"), Duration::from_secs(5)).map(|_| text("shown"))
        }
        "ask" => {
            if !policy()?.allow_ask {
                return Err("`ask` is disabled (mcp.allow_ask = false)".into());
            }
            let timeout = args.get("timeout_seconds").and_then(Value::as_f64).unwrap_or(300.0).clamp(1.0, 3600.0);
            let mut req = json!({"question": str_arg(args, "question").ok_or("missing `question`")?, "timeout": timeout});
            for k in ["title", "buttons", "position"] {
                if let Some(v) = args.get(k).filter(|v| !v.is_null()) {
                    req[k] = v.clone();
                }
            }
            let reply = ipc(&format!("ask {req}"), Duration::from_secs_f64(timeout + 5.0))?;
            let v: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
            if let Some(e) = v.get("error").and_then(Value::as_str) {
                return Err(e.to_string());
            }
            Ok(text(match v["answer"].as_str() {
                Some(a) => format!("The user clicked: {a}"),
                None => "No answer: the popup was closed or timed out.".into(),
            }))
        }
        "set_status" => {
            let t = str_arg(args, "text").unwrap_or("").replace('\n', " ");
            let secs = args.get("duration_seconds").and_then(Value::as_f64).unwrap_or(DEFAULT_STATUS_SECONDS);
            let req = if secs > 0.0 && !t.is_empty() { format!("set_var_for {secs} status {t}") } else { format!("set_var status {t}") };
            ipc(&req, Duration::from_secs(5)).map(|_| {
                text(match (t.is_empty(), secs > 0.0) {
                    (true, _) => "cleared".to_string(),
                    (false, true) => format!("shown for {secs} s"),
                    (false, false) => "shown until replaced or cleared".to_string(),
                })
            })
        }
        "screenshot" => {
            let p = policy()?;
            if !p.allow_screenshots {
                return Err("screenshots are disabled (mcp.allow_screenshots = false)".into());
            }
            let max = args.get("max_size").and_then(Value::as_u64).map(|m| m.clamp(64, 4096) as u32).unwrap_or(DEFAULT_MAX_SIZE);
            let windows = ipc_json("windows")?;
            let windows = windows.as_array().cloned().unwrap_or_default();
            let (img, what) = if let Some(id) = args.get("window_id").and_then(Value::as_u64) {
                let w = windows.iter().find(|w| w["id"].as_u64() == Some(id)).ok_or(format!("no managed window {id}"))?;
                if excluded(w, &p) {
                    return Err("this window's class is excluded from screenshots by the user's config".into());
                }
                (capture::window(id as u32)?, format!("window {id} \"{}\"", w["title"].as_str().unwrap_or("")))
            } else {
                let si = args.get("screen").and_then(Value::as_u64).unwrap_or(0) as usize;
                let screens = ipc_json("screens")?;
                let g = screens.get(si).ok_or(format!("no screen {si}"))?["geometry"].clone();
                let r = |k: &str| g[k].as_i64().unwrap_or(0) as i32;
                let (sx, sy) = (r("x"), r("y"));
                let mut img = capture::area(sx, sy, r("w") as u32, r("h") as u32)?;
                for w in windows.iter().filter(|w| w["visible"] == true && excluded(w, &p)) {
                    let gm = &w["geometry"];
                    let v = |k: &str| gm[k].as_i64().unwrap_or(0) as i32;
                    let b = v("border");
                    capture::black_out(&mut img, v("x") - sx, v("y") - sy, v("width") + 2 * b, v("height") + 2 * b);
                }
                (img, format!("screen {si}"))
            };
            let (w, h) = img.dimensions();
            let png = capture::encode_png(img, max)?;
            Ok(vec![
                json!({"type": "image", "data": base64(&png), "mimeType": "image/png"}),
                json!({"type": "text", "text": format!("{what}, captured at {w}x{h}")}),
            ])
        }
        "wait_for_window" => {
            let class = str_arg(args, "class");
            let title = str_arg(args, "title");
            if class.is_none() && title.is_none() {
                return Err("give `class` and/or `title`".into());
            }
            let timeout = Duration::from_secs_f64(args.get("timeout_seconds").and_then(Value::as_f64).unwrap_or(10.0).clamp(0.0, 600.0));
            let start = Instant::now();
            loop {
                let windows = ipc_json("windows")?;
                let found = windows.as_array().and_then(|v| {
                    v.iter()
                        .find(|w| {
                            class.is_none_or(|c| {
                                w["class"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(c))
                                    || w["instance"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(c))
                            }) && title.is_none_or(|t| w["title"].as_str().is_some_and(|x| x.contains(t)))
                        })
                        .cloned()
                });
                if let Some(w) = found {
                    return Ok(text(serde_json::to_string_pretty(&w).unwrap_or_default()));
                }
                if start.elapsed() >= timeout {
                    return Err("no matching window appeared before the timeout".into());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}

pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// Pixels from the X server.
mod capture {
    use image::RgbImage;
    use x11rb::connection::Connection;
    use x11rb::protocol::composite::ConnectionExt as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, Drawable, ImageFormat};

    type Conn = x11rb::rust_connection::RustConnection;

    fn connect() -> Result<(Conn, usize), String> {
        x11rb::connect(None).map_err(|e| format!("cannot connect to X: {e}"))
    }

    fn get(conn: &Conn, d: Drawable, x: i16, y: i16, w: u16, h: u16) -> Result<RgbImage, String> {
        let r = conn.get_image(ImageFormat::Z_PIXMAP, d, x, y, w, h, !0).map_err(|e| e.to_string())?.reply().map_err(|e| format!("{e:?}"))?;
        // 24/32-bit visuals: little-endian BGRX per pixel.
        let bpp = r.data.len() / (w as usize * h as usize).max(1);
        if bpp != 4 {
            return Err(format!("unsupported pixel format ({bpp} bytes per pixel)"));
        }
        let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
        for px in r.data.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        RgbImage::from_raw(w as u32, h as u32, rgb).ok_or_else(|| "bad image size".into())
    }

    /// A window's own contents. With a compositor the off-screen buffer is
    /// read (hidden keep_rendered windows, covered windows); otherwise the
    /// window must be on screen.
    pub fn window(win: u32) -> Result<RgbImage, String> {
        let (conn, _) = connect()?;
        let g = conn.get_geometry(win).map_err(|e| e.to_string())?.reply().map_err(|_| "window is gone".to_string())?;
        let composite = conn.composite_query_version(0, 4).ok().and_then(|c| c.reply().ok()).is_some();
        if composite {
            let pix = conn.generate_id().map_err(|e| e.to_string())?;
            if conn.composite_name_window_pixmap(win, pix).map_err(|e| e.to_string())?.check().is_ok() {
                let img = get(&conn, pix, 0, 0, g.width, g.height);
                let _ = conn.free_pixmap(pix);
                if let Ok(img) = img {
                    return Ok(img);
                }
            }
        }
        get(&conn, win, 0, 0, g.width, g.height).map_err(|_| {
            "the window is not on screen: capturing hidden windows needs a compositor (picom) and the window must stay \
             mapped (add its class to keep_rendered)"
                .to_string()
        })
    }

    /// A rectangle of the root window (what is on screen).
    pub fn area(x: i32, y: i32, w: u32, h: u32) -> Result<RgbImage, String> {
        let (conn, s) = connect()?;
        let root = conn.setup().roots[s].root;
        get(&conn, root, x as i16, y as i16, w as u16, h as u16)
    }

    pub fn black_out(img: &mut RgbImage, x: i32, y: i32, w: i32, h: i32) {
        let (iw, ih) = (img.width() as i32, img.height() as i32);
        for py in y.max(0)..(y + h).min(ih) {
            for px in x.max(0)..(x + w).min(iw) {
                img.put_pixel(px as u32, py as u32, image::Rgb([0, 0, 0]));
            }
        }
    }

    pub fn encode_png(img: RgbImage, max: u32) -> Result<Vec<u8>, String> {
        let (w, h) = img.dimensions();
        let img = if w.max(h) > max {
            let s = max as f32 / w.max(h) as f32;
            image::imageops::resize(&img, ((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1), image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encoding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn command_policy() {
        let p = McpCfg::default();
        assert!(check_command("to_group 2 ; set_layout max", &p).is_ok());
        assert!(check_command("spawn firefox", &p).is_err());
        assert!(check_command("next_layout ; spawn xterm", &p).is_err());
        assert!(check_command("quit", &McpCfg { allow_spawn: true, ..p.clone() }).is_err());
        assert!(check_command("spawn firefox", &McpCfg { allow_spawn: true, ..p.clone() }).is_ok());
        assert!(check_command("focus_next", &McpCfg { allow_commands: false, ..p }).is_err());
        assert!(check_command("fly away", &McpCfg::default()).is_err());
    }

    #[test]
    fn protocol() {
        let init = handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let list = handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"ask") && names.contains(&"screenshot"));
        let bad = handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "nope"})).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
        let unknown = handle(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "nope"}})).unwrap();
        assert_eq!(unknown["result"]["isError"], true);
    }
}
