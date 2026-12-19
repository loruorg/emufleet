//! The persisted half of the local API: whether it is on, and on which port.

use serde::{Deserialize, Serialize};

/// Port the server binds when the user has not chosen one.
pub const DEFAULT_PORT: u16 = 47321;

/// Stored under `api` in `config.json`. Every field is defaulted, so an older
/// file, or one with only some of these keys, still loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiConfig {
  /// Off until the user turns it on.
  pub enabled: bool,
  pub port: u16,
  /// A tool call through the stdio bridge starts the app when it is off.
  pub launch_from_bridge: bool,
  /// AI clients reach EmuFleet through the stdio bridge, also the ones that
  /// can use HTTP, so no client config holds the token.
  pub clients_use_bridge: bool,
}

impl Default for ApiConfig {
  fn default() -> Self {
    Self {
      enabled: false,
      port: DEFAULT_PORT,
      launch_from_bridge: false,
      clients_use_bridge: false,
    }
  }
}

/// Reject a port the server could never bind on purpose. Port 0 asks the OS for
/// any free port, which a client could then not find.
pub fn validate_port(port: u16) -> Result<u16, String> {
  if port < 1024 {
    return Err(format!(
      "Port {port} is reserved. Choose a port from 1024 to 65535."
    ));
  }
  Ok(port)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::config::AppConfig;

  #[test]
  fn an_old_config_without_api_fields_still_loads() {
    let old = r#"{"sdk_path":"/sdk","default_api_level":34}"#;
    let cfg: AppConfig = serde_json::from_str(old).expect("old config parses");
    assert_eq!(cfg.sdk_path.as_deref(), Some("/sdk"));
    assert_eq!(cfg.api, ApiConfig::default());
    assert!(!cfg.api.enabled, "the API is off until the user enables it");
    assert_eq!(cfg.api.port, DEFAULT_PORT);
  }

  #[test]
  fn a_partial_api_section_keeps_the_other_defaults() {
    let cfg: AppConfig =
      serde_json::from_str(r#"{"sdk_path":null,"api":{"enabled":true}}"#).expect("parses");
    assert!(cfg.api.enabled);
    assert_eq!(cfg.api.port, DEFAULT_PORT);
  }

  #[test]
  fn the_api_section_round_trips() {
    let cfg = AppConfig {
      api: ApiConfig {
        enabled: true,
        port: 50000,
        launch_from_bridge: true,
        clients_use_bridge: true,
      },
      ..AppConfig::default()
    };
    let json = serde_json::to_string(&cfg).expect("serialise");
    let back: AppConfig = serde_json::from_str(&json).expect("parse");
    assert_eq!(back.api, cfg.api);
  }

  #[test]
  fn reserved_ports_are_refused() {
    assert!(validate_port(0).is_err());
    assert!(validate_port(80).is_err());
    assert_eq!(validate_port(1024), Ok(1024));
    assert_eq!(validate_port(DEFAULT_PORT), Ok(DEFAULT_PORT));
  }
}
