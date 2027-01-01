//! Where EmuFleet keeps its data on the disk.

use std::path::PathBuf;

/// The name of the folder below the data and cache folders of the system.
#[cfg(not(windows))]
const ROOT_DIR_NAME: &str = "emufleet";
/// On Windows the per-user installer puts the app itself in
/// `%LOCALAPPDATA%\EmuFleet`, and the file system ignores case, so the root
/// takes the bundle identifier instead. That folder already holds the app's
/// log and WebView data, and the uninstaller's "delete the application data"
/// box removes it.
#[cfg(windows)]
const ROOT_DIR_NAME: &str = "com.emufleet.desktop";

fn env_path(name: &str) -> Option<PathBuf> {
  std::env::var_os(name)
    .filter(|value| !value.is_empty())
    .map(PathBuf::from)
}

/// Stands in for the folders of the user in unit tests.
#[cfg(test)]
fn test_sandbox() -> PathBuf {
  std::env::temp_dir().join(format!("emufleet-unit-{}", std::process::id()))
}

/// On Windows `%LOCALAPPDATA%`, not the roaming `%APPDATA%`: a roaming
/// profile would copy gigabytes at every sign-in and sign-out.
#[cfg(not(test))]
fn platform_data_dir() -> PathBuf {
  dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
fn platform_data_dir() -> PathBuf {
  test_sandbox().join("data")
}

/// `None` on Windows: its cache folder is the data folder itself, so the
/// cache goes inside the data root there.
#[cfg(not(test))]
fn platform_cache_dir() -> Option<PathBuf> {
  if cfg!(windows) {
    None
  } else {
    dirs::cache_dir()
  }
}

#[cfg(test)]
fn platform_cache_dir() -> Option<PathBuf> {
  Some(test_sandbox().join("cache"))
}

fn ensure_dir(dir: PathBuf) -> PathBuf {
  std::fs::create_dir_all(&dir).ok();
  dir
}

/// The data root, without making it. Another process, such as the MCP stdio
/// bridge, finds the files of the running app there.
pub fn data_root() -> PathBuf {
  env_path("EMUFLEET_DATA_DIR").unwrap_or_else(|| platform_data_dir().join(ROOT_DIR_NAME))
}

fn cache_root() -> PathBuf {
  env_path("EMUFLEET_CACHE_DIR").unwrap_or_else(|| match platform_cache_dir() {
    Some(dir) => dir.join(ROOT_DIR_NAME),
    None => data_root().join("cache"),
  })
}

pub fn config_dir() -> PathBuf {
  ensure_dir(data_root())
}

pub fn config_file() -> PathBuf {
  config_dir().join("config.json")
}

pub fn cache_dir() -> PathBuf {
  ensure_dir(cache_root())
}

/// File name of the local API's bearer token, in the data root.
pub const API_TOKEN_FILE_NAME: &str = "api-token";

/// The local API's bearer token. Owner-only permissions on unix.
pub fn api_token_file() -> PathBuf {
  config_dir().join(API_TOKEN_FILE_NAME)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn everything_is_below_one_root() {
    let root = data_root();
    assert!(root.ends_with(ROOT_DIR_NAME));
    assert_eq!(config_file(), root.join("config.json"));
    assert_eq!(api_token_file(), root.join(API_TOKEN_FILE_NAME));
    assert!(config_dir().is_dir() && cache_dir().is_dir());
  }

  #[test]
  fn a_variable_that_is_not_set_names_no_folder() {
    assert_eq!(env_path("EMUFLEET_TEST_VARIABLE_THAT_DOES_NOT_EXIST"), None);
  }
}
