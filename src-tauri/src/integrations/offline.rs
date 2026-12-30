//! The client files, changed by a process that is not the app: the command
//! line. The app sees the change when it reads the files again.

use super::{ClientStatus, Target, add_in, auth, bridge_problem, list_in, paths, remove_in};
use crate::api::standby::own_executable;
use crate::config::ConfigStore;
use crate::integrations::env::ClientEnv;
use std::path::{Path, PathBuf};

/// The bridge the app itself would write: `emufleet-mcp` beside it, else the
/// app with `--mcp-stdio`.
fn bridge(exe: &Path) -> (PathBuf, Vec<String>) {
  let name = if cfg!(windows) {
    "emufleet-mcp.exe"
  } else {
    "emufleet-mcp"
  };
  let beside = exe.with_file_name(name);
  if beside.is_file() {
    (beside, Vec::new())
  } else {
    (exe.to_path_buf(), vec!["--mcp-stdio".to_string()])
  }
}

fn target() -> Result<Target, String> {
  let config = ConfigStore::load().get().api;
  let exe = own_executable().ok_or("The path of this program could not be read.")?;
  let (command, args) = bridge(&exe);
  Ok(Target {
    port: config.port,
    token: auth::read_token(&paths::api_token_file()),
    bridge_problem: bridge_problem(&command),
    command: command.to_string_lossy().into_owned(),
    args,
    bridge_only: config.clients_use_bridge,
  })
}

fn env() -> Result<ClientEnv, String> {
  ClientEnv::from_process().ok_or_else(|| "The home folder is not available.".to_string())
}

pub fn list() -> Result<Vec<ClientStatus>, String> {
  Ok(list_in(&env()?, &target()?))
}

pub fn add(id: &str) -> Result<ClientStatus, String> {
  add_in(&env()?, id, &target()?)
}

pub fn remove(id: &str) -> Result<ClientStatus, String> {
  remove_in(&env()?, id, &target()?)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_bridge_is_the_console_binary_or_the_app() {
    let dir = tempfile::tempdir().expect("tempdir");
    let app = dir.path().join("emufleet");
    assert_eq!(bridge(&app), (app.clone(), vec!["--mcp-stdio".to_string()]));
    let name = if cfg!(windows) {
      "emufleet-mcp.exe"
    } else {
      "emufleet-mcp"
    };
    std::fs::write(dir.path().join(name), b"").expect("write");
    assert_eq!(bridge(&app), (dir.path().join(name), Vec::new()));
  }
}
