// Hide the companion console in Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// `emufleet --mcp-stdio` runs the MCP stdio bridge and never opens a window,
/// so a packaged app is its own bridge. MCP clients start it with piped stdio,
/// which a Windows GUI-subsystem process still receives.
fn main() -> std::process::ExitCode {
  if std::env::args().nth(1).as_deref() == Some("--mcp-stdio") {
    return emufleet_lib::mcp_stdio_bridge();
  }
  emufleet_lib::run();
  std::process::ExitCode::SUCCESS
}
