//! `spiderctl` — control a running Spider from the shell.

use spider_wm::command::HELP;
use spider_wm::ipc;

fn usage() {
    println!(
        "spiderctl — control Spider Window Manager\n\n\
         Usage:\n  \
           spiderctl <command> [args]     run a Spider command (see `spiderctl commands`)\n  \
           spiderctl state                JSON state of the current screen\n  \
           spiderctl windows              JSON list of managed windows\n  \
           spiderctl screens              JSON list of screens\n  \
           spiderctl keys                 configured key bindings\n  \
           spiderctl notify <title> [body]\n  \
           spiderctl popup-json '<json>'  show a popup described in JSON\n  \
           spiderctl ask '<json>'         ask a question, print the clicked button\n  \
           spiderctl set_var <name> [text]  text shown by `var` widgets (empty: clear)\n  \
           spiderctl set_var_for <seconds> <name> <text>  same, removed after a delay\n  \
           spiderctl commands             list every command\n  \
           spiderctl layouts              list layouts\n  \
           spiderctl default-config       print the default config\n\n\
         Examples:\n  \
           spiderctl to_group 3\n  \
           spiderctl spawn firefox\n  \
           spiderctl notify \"Build done\" \"cargo finished in 12s\"\n  \
           spiderctl popup-json '{{\"title\":\"Hi\",\"buttons\":[{{\"label\":\"OK\",\"command\":\"close_popups\"}}]}}'\n  \
           spiderctl ask '{{\"question\":\"Reboot now?\",\"buttons\":[\"Yes\",\"No\"],\"timeout\":60}}'\n\n\
         AI agents: `spider-mcp` is a Model Context Protocol server (claude mcp add spiderWM -- spider-mcp)."
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        return usage();
    }
    let req = match args[0].as_str() {
        "commands" => {
            for (n, a, d) in HELP {
                println!("{:<52} {}", format!("{n} {a}"), d);
            }
            return;
        }
        "layouts" => return println!("{}", spider_wm::layout::LAYOUTS.join("\n")),
        "default-config" => return print!("{}", spider_wm::config::DEFAULT_CONFIG),
        "notify" => format!("notify {}|{}", args.get(1).cloned().unwrap_or_default(), args.get(2..).unwrap_or_default().join(" ")),
        "ask" => {
            // Waits for the click; prints the label (nothing when dismissed).
            let reply = ipc::request_timeout(&format!("ask {}", args[1..].join(" ")), None).unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&reply).unwrap_or_default();
            if let Some(e) = v["error"].as_str() {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
            match v["answer"].as_str() {
                Some(a) => return println!("{a}"),
                None => std::process::exit(2),
            }
        }
        "popup-json" => format!("popup-json {}", args[1..].join(" ")),
        _ => args.join(" "),
    };
    match ipc::request(&req) {
        Ok(r) => {
            if r.starts_with("error:") {
                eprintln!("{r}");
                std::process::exit(1);
            }
            if r != "ok" {
                println!("{r}");
            }
        }
        Err(e) => {
            eprintln!("spiderctl: cannot reach Spider at {} ({e})", ipc::socket_path().display());
            std::process::exit(1);
        }
    }
}
