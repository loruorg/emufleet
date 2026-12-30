//! The console binary of EmuFleet. With a command it is the command line
//! (`emufleet-mcp --help`), and with none the MCP stdio bridge: it forwards
//! newline-delimited JSON-RPC from stdin to the running app's local API and
//! writes each reply to stdout. The app itself has no stdio on Windows.

fn main() -> std::process::ExitCode {
  emufleet_lib::console()
}
