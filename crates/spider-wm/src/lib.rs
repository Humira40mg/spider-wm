//! # Spider Window Manager
//!
//! A tiling window manager for X11 written in Rust, inspired by Qtile.
//!
//! Use it as a binary (`spider-wm`, configured with
//! `~/.config/spider/config.toml`), or as a library to write your whole
//! configuration — including custom widgets — in Rust:
//!
//! ```no_run
//! use spider_wm::Config;
//! use spider_extra::widget::{builtin, GroupBox};
//!
//! let cfg = Config::default_config().widgets(|_screen| {
//!     vec![
//!         Box::new(GroupBox::default()),
//!         Box::new(builtin::window_name()),
//!         Box::new(builtin::clock("%H:%M")),
//!     ]
//! });
//! spider_wm::run(cfg).unwrap();
//! ```

pub mod command;
pub mod config;
pub mod ipc;
pub mod keys;
mod keysym_table;
pub mod layout;
pub mod mcp;
pub mod tray;
pub mod wm;
pub mod xutil;

pub use command::Cmd;
pub use config::Config;
pub use spider_extra as extra;

/// Runs the window manager until it quits. Handles `restart` by re-executing
/// the current binary.
pub fn run(cfg: Config) -> Result<(), Box<dyn std::error::Error>> {
    run_with(cfg, None, None)
}

pub fn run_with(
    cfg: Config,
    config_path: Option<std::path::PathBuf>,
    config_error: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut cfg = cfg;
    let mut config_error = config_error;
    loop {
        spider_extra::theme::set_current(cfg.theme.clone());
        let factory = cfg.widget_factory.clone();
        let mut wm = wm::Wm::new(cfg, config_path.clone(), config_error.take())?;
        eprintln!("spider: started (socket {})", ipc::socket_path().display());
        wm.run()?;
        let restart = wm.restart;
        drop(wm);
        if !restart {
            return Ok(());
        }
        use std::os::unix::process::CommandExt;
        eprintln!("spider: restarting");
        if let Some(exe) = current_exe() {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let err = std::process::Command::new(&exe).args(args).exec();
            eprintln!("spider: exec {} failed ({err}), restarting in-process", exe.display());
        }
        // Fallback: restart inside this process with a freshly loaded config.
        let (c, e) = Config::load(config_path.as_deref());
        cfg = c;
        if cfg.widget_factory.is_none() {
            cfg.widget_factory = factory;
        }
        config_error = e;
    }
}

/// Path of the running binary, even if it was replaced on disk (upgrade).
fn current_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe.exists() {
        return Some(exe);
    }
    let s = exe.to_string_lossy();
    let p = std::path::PathBuf::from(s.trim_end_matches(" (deleted)"));
    p.exists().then_some(p)
}
