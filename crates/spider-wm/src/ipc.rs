//! IPC over a Unix socket: one request line in, one reply out.
//! Used by `spiderctl` and by scripts (`echo next_layout | socat - UNIX:…`).

use serde::Deserialize;
use spider_extra::popup::{Popup, PopupPos};
use spider_extra::Theme;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// Socket path for the current `$DISPLAY`.
pub fn socket_path() -> PathBuf {
    let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()).replace(['/', ':'], "_");
    let fallback = || PathBuf::from(format!("/tmp/spider-{}", unsafe { libc::getuid() }));
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        // Unix socket paths are limited to ~108 bytes.
        .filter(|d| d.as_os_str().len() < 80)
        .unwrap_or_else(fallback);
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("spider{display}.sock"))
}

pub struct Ipc {
    listener: UnixListener,
    path: PathBuf,
}

impl Ipc {
    pub fn bind() -> std::io::Result<Ipc> {
        let path = socket_path();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Ipc { listener, path })
    }

    pub fn fd(&self) -> i32 {
        self.listener.as_raw_fd()
    }

    /// Accepts every pending connection and reads its request line.
    pub fn accept_all(&self) -> Vec<(String, UnixStream)> {
        let mut out = Vec::new();
        while let Ok((s, _)) = self.listener.accept() {
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let mut line = String::new();
            if BufReader::new(&s).read_line(&mut line).is_ok() && !line.trim().is_empty() {
                out.push((line, s));
            }
        }
        out
    }
}

impl Drop for Ipc {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn reply(s: &mut UnixStream, msg: &str) {
    let _ = s.write_all(msg.as_bytes());
    let _ = s.write_all(b"\n");
}

/// Sends one request and returns the reply.
pub fn request(msg: &str) -> std::io::Result<String> {
    request_timeout(msg, Some(Duration::from_secs(5)))
}

/// Same, waiting at most `timeout` for the reply (`None`: forever).
pub fn request_timeout(msg: &str, timeout: Option<Duration>) -> std::io::Result<String> {
    let mut s = UnixStream::connect(socket_path())?;
    s.set_read_timeout(timeout)?;
    s.write_all(msg.replace('\n', " ").as_bytes())?;
    s.write_all(b"\n")?;
    let mut out = String::new();
    std::io::Read::read_to_string(&mut s, &mut out)?;
    Ok(out.trim_end().to_string())
}

/// JSON description of a popup, so shell scripts can build popups too:
///
/// ```json
/// {"title": "Backup", "text": "Done!", "progress": 1.0,
///  "buttons": [{"label": "Open", "command": "spawn thunar ~/backup"}],
///  "position": "top_right", "timeout": 5}
/// ```
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct PopupSpec {
    pub name: Option<String>,
    pub title: Option<String>,
    pub text: Option<String>,
    pub width: Option<u32>,
    pub position: Option<String>,
    pub timeout: Option<f64>,
    pub progress: Option<f32>,
    pub slider: Option<SliderSpec>,
    pub image: Option<String>,
    pub buttons: Vec<ButtonSpec>,
    pub entries: Vec<ButtonSpec>,
    pub keyboard: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ButtonSpec {
    pub label: String,
    #[serde(default)]
    pub command: String,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SliderSpec {
    /// Command template, `{}` is replaced by the value in percent.
    pub command: String,
    pub value: f32,
}

impl PopupSpec {
    pub fn parse(json: &str) -> Result<PopupSpec, String> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    pub fn build(&self, theme: &Theme) -> Popup {
        let mut p = Popup::new(self.name.clone().unwrap_or_else(|| "script".into()))
            .theme(theme.clone())
            .width(self.width.unwrap_or(340))
            .commands(true)
            .keyboard(self.keyboard.unwrap_or(!self.entries.is_empty()));
        p.pos = self.position.as_deref().and_then(|s| s.parse::<PopupPos>().ok()).unwrap_or(PopupPos::Center);
        if let Some(t) = self.timeout {
            p = p.timeout(Duration::from_secs_f64(t));
        }
        if let Some(i) = &self.image {
            p = p.image(i, 64.0);
        }
        if let Some(t) = &self.title {
            p = p.title(t);
        }
        if let Some(t) = &self.text {
            p = p.text(t);
        }
        if let Some(v) = self.progress {
            p = p.progress(v);
        }
        if let Some(s) = &self.slider {
            p = p.slider(&s.command, s.value).close_on_click(false);
        }
        for e in &self.entries {
            p = p.menu_entry(&e.command, &e.label);
        }
        if !self.buttons.is_empty() {
            let b: Vec<(&str, &str)> = self.buttons.iter().map(|b| (b.command.as_str(), b.label.as_str())).collect();
            p = p.buttons(&b);
        }
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_spec() {
        let s = PopupSpec::parse(r#"{"title":"Hi","text":"x","buttons":[{"label":"OK","command":"close_popups"}],"position":"top_right"}"#).unwrap();
        let p = s.build(&Theme::default());
        assert_eq!(p.pos, PopupPos::TopRight);
        assert!(p.items.len() >= 3);
        assert!(PopupSpec::parse(r#"{"nope":1}"#).is_err());
    }
}
