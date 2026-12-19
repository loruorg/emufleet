//! MCP stdio bridge: forwards newline-delimited JSON-RPC from stdin to the
//! running EmuFleet app's local API and writes each reply to stdout. A console
//! binary, so it keeps its stdio on Windows too.

fn main() -> std::process::ExitCode {
  emufleet_lib::mcp_stdio_bridge()
}
