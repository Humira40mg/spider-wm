use spider_wm::config::{Config, DEFAULT_CONFIG};

fn usage() {
    println!(
        "Spider Window Manager {}\n\n\
         Usage: spider-wm [OPTIONS]\n\n\
         Options:\n  \
           -c, --config <FILE>   use this configuration file\n  \
           --check [FILE]        validate a configuration file and exit\n  \
           --default-config      print the default configuration\n  \
           -v, --version         print the version\n  \
           -h, --help            print this help\n\n\
         Add `exec spider-wm` to ~/.xinitrc, or install spider.desktop for your display manager.",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut path = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return usage(),
            "-v" | "--version" => return println!("spider-wm {}", env!("CARGO_PKG_VERSION")),
            "--default-config" => return print!("{DEFAULT_CONFIG}"),
            "-c" | "--config" => {
                i += 1;
                path = args.get(i).map(std::path::PathBuf::from);
            }
            "--check" => {
                let p = args.get(i + 1).map(std::path::PathBuf::from).unwrap_or_else(Config::path);
                let r = std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|s| Config::from_toml(&s).map(|_| ()));
                match r {
                    Ok(()) => println!("{}: OK", p.display()),
                    Err(e) => {
                        eprintln!("{}: {e}", p.display());
                        std::process::exit(1);
                    }
                }
                return;
            }
            other => {
                eprintln!("unknown argument `{other}`");
                usage();
                std::process::exit(2);
            }
        }
        i += 1;
    }
    let (cfg, err) = Config::load(path.as_deref());
    if let Some(e) = &err {
        eprintln!("spider: config error, using defaults: {e}");
    }
    if let Err(e) = spider_wm::run_with(cfg, path, err) {
        eprintln!("spider: {e}");
        std::process::exit(1);
    }
}
