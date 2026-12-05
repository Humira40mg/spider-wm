//! `spider-mcp`: Model Context Protocol server for Spider (stdio).
//!
//! claude mcp add spiderWM -- spider-mcp

fn main() {
    if std::env::args().any(|a| a == "-h" || a == "--help") {
        println!("spider-mcp — MCP server (stdio) that lets AI agents see and drive Spider.\n\nRegister it with:  claude mcp add spiderWM -- spider-mcp\nPolicy: the [mcp] section of the Spider config.");
        return;
    }
    if let Err(e) = spider_wm::mcp::serve() {
        eprintln!("spider-mcp: {e}");
        std::process::exit(1);
    }
}
