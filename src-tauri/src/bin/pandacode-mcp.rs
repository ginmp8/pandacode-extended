#[tokio::main]
async fn main() {
    if std::env::args_os().len() > 1 {
        eprintln!("pandacode-mcp reads MCP JSON-RPC from stdin; it accepts no identity arguments.");
        std::process::exit(2);
    }
    if let Err(error) = pandacode_lib::run_local_mcp_stdio().await {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
