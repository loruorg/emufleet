//! What config path resolution reads from the environment, captured once.
//!
//! An app opened from the Finder or a desktop launcher does not get the
//! variables the user sets in their shell profile, and a client run from a
//! terminal does. So a variable the process does not have is read from the
//! user's login shell, once per app run.
//!
//! Tests build a [`ClientEnv`] over a temporary home instead of changing the
//! process environment, which tests running in parallel would race on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// The longest wait for the login shell to print the variables.
const SHELL_TIMEOUT: Duration = Duration::from_secs(5);
/// Starts the variable list in the shell's output, after anything a profile
/// prints.
const MARKER: &str = "EMUFLEET-VARS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
  MacOs,
  Linux,
  Windows,
}

impl Platform {
  pub fn current() -> Self {
    if cfg!(target_os = "windows") {
      Self::Windows
    } else if cfg!(target_os = "macos") {
      Self::MacOs
    } else {
      Self::Linux
    }
  }
}

/// Variables that move a client's config folder. Each one is honoured only
/// where that client honours it.
const VARS: &[&str] = &[
  "APPDATA",
  "XDG_CONFIG_HOME",
  "CLAUDE_CONFIG_DIR",
  "CODEX_HOME",
  "GROK_HOME",
  "KIMI_CODE_HOME",
  "CLINE_DIR",
  "COPILOT_HOME",
  "PI_CODING_AGENT_DIR",
  "KIRO_HOME",
  "QWEN_HOME",
  "CONTINUE_GLOBAL_DIR",
  "CRUSH_GLOBAL_CONFIG",
];

#[derive(Debug, Clone)]
pub struct ClientEnv {
  pub platform: Platform,
  pub home: PathBuf,
  vars: BTreeMap<&'static str, PathBuf>,
}

impl ClientEnv {
  pub fn from_process() -> Option<Self> {
    let mut vars: BTreeMap<&'static str, PathBuf> = VARS
      .iter()
      .filter_map(|name| {
        std::env::var_os(name)
          .filter(|value| !value.is_empty())
          .map(|value| (*name, PathBuf::from(value)))
      })
      .collect();
    for (name, value) in login_shell_vars() {
      vars.entry(name).or_insert_with(|| value.clone());
    }
    Some(Self {
      platform: Platform::current(),
      // The clients resolve the home folder the same way: USERPROFILE on
      // Windows, HOME elsewhere.
      home: std::env::home_dir()?,
      vars,
    })
  }

  /// An environment over `home` with no variables set.
  #[cfg(test)]
  pub fn at(platform: Platform, home: PathBuf) -> Self {
    Self {
      platform,
      home,
      vars: BTreeMap::new(),
    }
  }

  /// The same environment with `name` set to `path`.
  #[cfg(test)]
  pub fn with(mut self, name: &'static str, path: PathBuf) -> Self {
    self.vars.insert(name, path);
    self
  }

  /// `name` when it is set, else `fallback`.
  pub fn var_or(&self, name: &str, fallback: impl FnOnce() -> PathBuf) -> PathBuf {
    self.vars.get(name).cloned().unwrap_or_else(fallback)
  }

  pub fn dot(&self, name: &str) -> PathBuf {
    self.home.join(name)
  }

  /// `$XDG_CONFIG_HOME`, else `~/.config`, on every platform: the clients
  /// that use this layout use it on Windows too.
  pub fn config_home(&self) -> PathBuf {
    self.var_or("XDG_CONFIG_HOME", || self.dot(".config"))
  }

  fn appdata(&self) -> PathBuf {
    self.var_or("APPDATA", || self.home.join("AppData").join("Roaming"))
  }

  /// Where desktop apps keep user data: Application Support on macOS, the
  /// roaming AppData folder on Windows, the XDG config folder on Linux.
  pub fn app_support(&self) -> PathBuf {
    match self.platform {
      Platform::MacOs => self.home.join("Library").join("Application Support"),
      Platform::Windows => self.appdata(),
      Platform::Linux => self.config_home(),
    }
  }

  /// The user folder of VS Code, where its extensions keep global storage.
  pub fn vscode_user(&self) -> PathBuf {
    self.app_support().join("Code").join("User")
  }

  /// `path` with the home folder written as `~`, for sentences and rows.
  pub fn display(&self, path: &Path) -> String {
    match path.strip_prefix(&self.home) {
      Ok(rest) if self.platform == Platform::Windows => format!("~\\{}", rest.display()),
      Ok(rest) => format!("~/{}", rest.display()),
      Err(_) => path.display().to_string(),
    }
  }
}

/// The variables of [`VARS`] that the user's login shell sets, read once.
/// Empty on Windows, where an app gets the user's variables at any start.
fn login_shell_vars() -> &'static BTreeMap<&'static str, PathBuf> {
  static VARS_FROM_SHELL: OnceLock<BTreeMap<&'static str, PathBuf>> = OnceLock::new();
  VARS_FROM_SHELL.get_or_init(|| {
    if cfg!(windows) {
      return BTreeMap::new();
    }
    let shell = std::env::var_os("SHELL")
      .filter(|shell| !shell.is_empty())
      .unwrap_or_else(|| "/bin/sh".into());
    let mut command = crate::runtime::proc::hidden_command(shell);
    command.args(["-l", "-i", "-c", &print_script()]);
    match crate::runtime::proc::capture(command, SHELL_TIMEOUT) {
      Ok(captured) => parse_printed(&captured.stdout_text()),
      Err(error) => {
        ::log::debug!("could not read the login shell's variables: {error}");
        BTreeMap::new()
      }
    }
  })
}

/// A shell line that prints the marker, then `NAME=value` for each variable,
/// each one ended by a NUL byte.
fn print_script() -> String {
  let mut script = format!("printf '\\0{MARKER}\\0'");
  for name in VARS {
    script.push_str(&format!("; printf '%s=%s\\0' {name} \"${name}\""));
  }
  script
}

/// The non-empty variables after the marker.
fn parse_printed(output: &str) -> BTreeMap<&'static str, PathBuf> {
  let Some((_, list)) = output.split_once(&format!("\0{MARKER}\0")) else {
    return BTreeMap::new();
  };
  list
    .split('\0')
    .filter_map(|pair| {
      let (name, value) = pair.split_once('=')?;
      let name = VARS.iter().find(|known| **known == name)?;
      (!value.is_empty()).then(|| (*name, PathBuf::from(value)))
    })
    .collect()
}

#[cfg(test)]
mod shell_tests {
  use super::*;

  #[test]
  fn printed_variables_are_read_after_the_marker() {
    let output = format!(
      "Welcome!\nCODEX_HOME=/fake\0\0{MARKER}\0CODEX_HOME=/Users/a/.codex-work\0XDG_CONFIG_HOME=\0NOT_OURS=/x\0"
    );
    let vars = parse_printed(&output);
    assert_eq!(vars.len(), 1, "{vars:?}");
    assert_eq!(vars["CODEX_HOME"], PathBuf::from("/Users/a/.codex-work"));
    assert!(parse_printed("no marker here").is_empty());
  }

  #[cfg(unix)]
  #[test]
  fn the_script_prints_what_the_shell_has() {
    let mut command = std::process::Command::new("/bin/sh");
    command
      .env("CODEX_HOME", "/tmp/codex here")
      .args(["-c", &print_script()]);
    let output = command.output().expect("sh");
    let vars = parse_printed(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(vars["CODEX_HOME"], PathBuf::from("/tmp/codex here"));
  }
}
