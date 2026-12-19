//! HTTP proxy and DNS server configuration.
//!
//! Two settings that look alike from the UI and are not alike at all
//! underneath, which is the whole reason this module states the difference
//! rather than hiding it:
//!
//! | | applies | reaches the device by |
//! |---|---|---|
//! | proxy | **immediately**, and again at next launch | `proxy set` on the console, `-http-proxy` at launch |
//! | DNS   | **only at next launch** | `-dns-server` at launch, nothing else |
//!
//! There is no console verb that changes DNS on a running emulator. Saving a
//! DNS setting therefore cannot take effect until the device restarts, and
//! [`DnsServers`] exists partly so the UI has something concrete to say that
//! with instead of appearing to succeed.
//!
//! # Verified formats
//!
//! Both come from the shipped emulator's own help on this machine
//! (`emulator 36.2.12.0`), not from documentation:
//!
//! ```text
//! $ emulator -help-http-proxy
//!   <proxy> can be one of the following:
//!     http://<server>:<port>
//!     http://<username>:<password>@<server>:<port>
//!   the 'http://' prefix can be omitted. If '-http-proxy <proxy>' is not used,
//!   the 'http_proxy' environment variable is looked up [...]
//!
//! $ adb -s emulator-5554 emu help proxy set
//!   'proxy set http://[username:password@]<machineName>:<port>'
//!   Sets an HTTP proxy server for all TCP network connections.
//!   The 'http://' prefix is optional.
//!
//! $ emulator -help-dns-server
//!   <servers> must be a comma-separated list of up to 4 DNS server names or
//!   IP addresses.
//! ```
//!
//! The launch flag and the console verb take the **same** grammar, which is why
//! one [`ProxyConfig`] renders both.
//!
//! # A malformed proxy fails loudly on one path and silently on the other
//!
//! Both were measured. The console refuses:
//!
//! ```text
//! $ adb -s emulator-5554 emu proxy set http://bob@127.0.0.1:3128
//! KO: Failed to set proxy
//! ```
//!
//! The launch flag does **not**. It warns and starts the device anyway:
//!
//! ```text
//! $ emulator -avd hoooh -http-proxy http://bob@127.0.0.1:3128
//! WARNING | Ignoring invalid http proxy: Bad format: missing colon between
//!           username and password
//! ```
//!
//! The device then runs with no proxy at all, while every UI that trusts the
//! saved setting says one is in effect — the worst kind of failure, because
//! nothing surfaces. It is also the emulator naming the exact rule: the colon
//! between user name and password is **required**, even when the password is
//! empty. [`ProxyConfig::render`] therefore always writes it, so this cannot
//! happen from here on either path.
//!
//! # There is no `proxy get`
//!
//! Verified against the running emulator — the verb simply does not exist:
//!
//! ```text
//! $ adb -s emulator-5554 emu proxy get
//! manage network proxy server settings
//! available sub-commands:
//!     set              set the proxy server to use
//!     clear            clear proxy server setting
//! KO:  bad sub-command
//! ```
//!
//! So a proxy can be *written* to a device but never *read back* from it. Any
//! "current proxy" this app shows is its own record of what it last sent.
//!
//! # The proxy is the route gateway
//!
//! A routed device's proxy is its local gateway on 127.0.0.1
//! ([`crate::egress::gateway`]). Loopback always passes the emulator's
//! reachability check for `proxy set`. The gateway's credentials are random,
//! per device, and kept in memory only. A user's own proxy and its password
//! live in the route library ([`crate::egress::library`]). The `proxy` field
//! of the old per-device settings is read once, to move it there.

use serde::{Deserialize, Serialize};

use super::{NetError, NetErrorKind};

/// The most DNS servers `-dns-server` accepts. Verbatim from
/// `emulator -help-dns-server`: "a comma-separated list of up to 4 DNS server
/// names or IP addresses".
pub const MAX_DNS_SERVERS: usize = 4;

// ---------------------------------------------------------------------------
// Proxy
// ---------------------------------------------------------------------------

/// An HTTP proxy, in the shape both `-http-proxy` and `proxy set` accept.
///
/// Held decomposed rather than as one string so the password can be kept out
/// of everything that displays it. [`ProxyConfig::render`] puts it back
/// together in the emulator's grammar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
  /// Host name or IP of the proxy. Never empty.
  pub host: String,
  /// Proxy port. Never zero.
  pub port: u16,
  /// Optional user name for a proxy that authenticates.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub username: Option<String>,
  /// Optional password.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub password: Option<String>,
}

impl ProxyConfig {
  /// The string to hand `proxy set` or `-http-proxy`.
  ///
  /// Always written with the `http://` prefix. The prefix is optional in the
  /// grammar, but including it means the value logged next to a launch is the
  /// unambiguous one.
  ///
  /// # A user name is always followed by a colon
  ///
  /// Even when there is no password. This is not tidiness; the emulator
  /// refuses the other spelling. Measured against the running emulator:
  ///
  /// ```text
  /// $ adb -s emulator-5554 emu proxy set http://bob:pw@127.0.0.1:3128
  /// OK
  /// $ adb -s emulator-5554 emu proxy set http://bob@127.0.0.1:3128
  /// KO: Failed to set proxy
  /// $ adb -s emulator-5554 emu proxy set http://bob:@127.0.0.1:3128
  /// OK
  /// ```
  ///
  /// So the separator is required and an empty password is not. The emulator's
  /// own help writes the group as `[username:password@]`, which offers the two
  /// together and never a bare user name — reading it as "the password is
  /// optional" is the mistake, and it costs a `KO: Failed to set proxy` with no
  /// hint of which part was wrong. Rendering the colon keeps a
  /// user-with-no-password working instead of refusing it.
  pub fn render(&self) -> String {
    match (&self.username, &self.password) {
      (Some(user), Some(pass)) => {
        format!("http://{user}:{pass}@{}:{}", self.host, self.port)
      }
      (Some(user), None) => format!("http://{user}:@{}:{}", self.host, self.port),
      _ => format!("http://{}:{}", self.host, self.port),
    }
  }

  /// The same string with the password replaced by `***`.
  ///
  /// This is the only form that may be shown, logged, or returned across the
  /// IPC boundary.
  pub fn redacted(&self) -> String {
    match (&self.username, &self.password) {
      (Some(user), Some(_)) => format!("http://{user}:***@{}:{}", self.host, self.port),
      (Some(user), None) => format!("http://{user}@{}:{}", self.host, self.port),
      _ => format!("http://{}:{}", self.host, self.port),
    }
  }

  /// The `-http-proxy <proxy>` pair for a launch command line.
  pub fn launch_flags(&self) -> Vec<String> {
    vec!["-http-proxy".to_string(), self.render()]
  }
}

// ---------------------------------------------------------------------------
// DNS
// ---------------------------------------------------------------------------

/// The DNS servers to pass as `-dns-server`.
///
/// Launch-time only. Nothing in the console command table changes a running
/// emulator's resolvers, so this always describes the *next* start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsServers {
  /// Between one and [`MAX_DNS_SERVERS`] host names or IP addresses.
  pub servers: Vec<String>,
}

impl DnsServers {
  /// Parse a comma-separated list, in the grammar `-dns-server` documents.
  ///
  /// Empty entries are skipped so a trailing comma is forgiven, but an input
  /// that produces no entries at all is an error rather than a silent no-op.
  pub fn parse(input: &str) -> Result<Self, NetError> {
    let servers: Vec<String> = input
      .split(',')
      .map(str::trim)
      .filter(|part| !part.is_empty())
      .map(str::to_string)
      .collect();
    Self::new(servers)
  }

  /// Validate an already-split list.
  pub fn new(servers: Vec<String>) -> Result<Self, NetError> {
    if servers.is_empty() {
      return Err(invalid(
        "Enter at least one DNS server, for example 8.8.8.8.",
      ));
    }
    if servers.len() > MAX_DNS_SERVERS {
      return Err(invalid(format!(
        "The emulator accepts at most {MAX_DNS_SERVERS} DNS servers; {} were given. Remove {}.",
        servers.len(),
        servers.len() - MAX_DNS_SERVERS
      )));
    }
    for server in &servers {
      validate_dns_server(server)?;
    }
    Ok(Self { servers })
  }

  /// The comma-separated value for `-dns-server`.
  pub fn render(&self) -> String {
    self.servers.join(",")
  }

  /// The `-dns-server <servers>` pair for a launch command line.
  pub fn launch_flags(&self) -> Vec<String> {
    vec!["-dns-server".to_string(), self.render()]
  }
}

/// One DNS server entry: an IP address or a host name.
///
/// The emulator does not validate this for us in any way we can observe before
/// launch, so a typo here becomes a device with no working DNS and no
/// explanation. The rules are deliberately narrow.
fn validate_dns_server(server: &str) -> Result<(), NetError> {
  if server.chars().any(char::is_whitespace) {
    return Err(invalid(format!(
      "\"{server}\" is not a valid DNS server: it contains a space. Separate several servers with commas."
    )));
  }
  if server.chars().any(char::is_control) {
    return Err(invalid(
      "A DNS server cannot contain control characters.".to_string(),
    ));
  }
  if server.parse::<std::net::IpAddr>().is_ok() {
    return Ok(());
  }
  // Not an IP, so it must look like a host name. A bare label such as
  // `localhost` is legal.
  let is_hostname = !server.is_empty()
    && server.len() <= 253
    && !server.starts_with('.')
    && !server.ends_with('.')
    && !server.contains("..")
    && server
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
  if is_hostname {
    Ok(())
  } else {
    Err(invalid(format!(
      "\"{server}\" is not an IP address or a host name. Use something like 8.8.8.8 or dns.example.com."
    )))
  }
}

fn invalid(message: impl Into<String>) -> NetError {
  NetError::new(NetErrorKind::Invalid, message)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn proxy(username: Option<&str>, password: Option<&str>) -> ProxyConfig {
    ProxyConfig {
      host: "10.0.0.9".to_string(),
      port: 3128,
      username: username.map(str::to_string),
      password: password.map(str::to_string),
    }
  }

  // -- rendering ------------------------------------------------------------

  /// The emulator refuses `bob@host:8080` and accepts `bob:@host:8080`, so a
  /// user with no password has to be rendered with the colon. Before this was
  /// measured, saving such a proxy answered `KO: Failed to set proxy` and named
  /// nothing.
  #[test]
  fn a_user_with_no_password_keeps_the_colon_the_emulator_requires() {
    assert_eq!(
      proxy(Some("bob"), None).render(),
      "http://bob:@10.0.0.9:3128"
    );
  }

  #[test]
  fn a_proxy_with_no_credentials_has_no_stray_colon() {
    assert_eq!(proxy(None, None).render(), "http://10.0.0.9:3128");
  }

  #[test]
  fn credentials_render_in_the_emulator_grammar() {
    assert_eq!(
      proxy(Some("bob"), Some("hunter2")).render(),
      "http://bob:hunter2@10.0.0.9:3128"
    );
  }

  // -- redaction ------------------------------------------------------------

  #[test]
  fn redaction_removes_the_password_and_keeps_everything_else() {
    let shown = proxy(Some("bob"), Some("hunter2")).redacted();
    assert_eq!(shown, "http://bob:***@10.0.0.9:3128");
    assert!(!shown.contains("hunter2"), "the password leaked: {shown}");
  }

  #[test]
  fn redaction_of_a_proxy_without_credentials_is_the_plain_address() {
    assert_eq!(proxy(None, None).redacted(), "http://10.0.0.9:3128");
  }

  // -- launch flags ---------------------------------------------------------

  #[test]
  fn the_proxy_launch_flag_is_the_pair_the_emulator_documents() {
    assert_eq!(
      proxy(None, None).launch_flags(),
      vec![
        "-http-proxy".to_string(),
        "http://10.0.0.9:3128".to_string()
      ]
    );
  }

  #[test]
  fn a_launch_flag_value_is_one_argv_entry_so_credentials_cannot_split_it() {
    let flags = proxy(Some("bob"), Some("hunter2")).launch_flags();
    assert_eq!(flags.len(), 2, "the value must stay a single argument");
    assert!(!flags[1].contains(' '));
  }

  // -- DNS ------------------------------------------------------------------

  #[test]
  fn a_single_dns_server_parses() {
    let dns = DnsServers::parse("8.8.8.8").expect("parse");
    assert_eq!(dns.servers, vec!["8.8.8.8".to_string()]);
    assert_eq!(dns.render(), "8.8.8.8");
  }

  #[test]
  fn four_dns_servers_are_allowed_and_five_are_not() {
    assert!(DnsServers::parse("1.1.1.1,8.8.8.8,9.9.9.9,8.8.4.4").is_ok());
    let error = DnsServers::parse("1.1.1.1,8.8.8.8,9.9.9.9,8.8.4.4,1.0.0.1").expect_err("five");
    assert!(error.message.contains('4'), "{}", error.message);
    assert!(
      error.message.contains("Remove 1"),
      "the message should say how many to remove: {}",
      error.message
    );
  }

  #[test]
  fn whitespace_around_commas_is_forgiven() {
    let dns = DnsServers::parse(" 1.1.1.1 , 8.8.8.8 ").expect("parse");
    assert_eq!(
      dns.servers,
      vec!["1.1.1.1".to_string(), "8.8.8.8".to_string()]
    );
  }

  #[test]
  fn a_trailing_comma_is_forgiven() {
    let dns = DnsServers::parse("1.1.1.1,").expect("parse");
    assert_eq!(dns.servers.len(), 1);
  }

  #[test]
  fn an_input_with_no_servers_at_all_is_refused_rather_than_ignored() {
    assert!(DnsServers::parse("").is_err());
    assert!(DnsServers::parse(",,,").is_err());
  }

  #[test]
  fn ipv6_dns_addresses_are_accepted() {
    let dns = DnsServers::parse("2001:4860:4860::8888").expect("parse");
    assert_eq!(dns.servers.len(), 1);
  }

  #[test]
  fn host_names_are_accepted() {
    assert!(DnsServers::parse("dns.example.com").is_ok());
    assert!(DnsServers::parse("localhost").is_ok());
  }

  #[test]
  fn a_dns_entry_with_a_space_is_refused_by_name() {
    let error = DnsServers::parse("8.8.8.8 9.9.9.9").expect_err("space");
    assert!(error.message.contains("space"), "{}", error.message);
  }

  #[test]
  fn a_junk_dns_entry_is_refused_and_quoted_back() {
    let error = DnsServers::parse("not a dns!").expect_err("junk");
    assert!(error.message.contains("not"), "{}", error.message);
  }

  #[test]
  fn a_dns_entry_with_a_url_scheme_is_refused() {
    assert!(DnsServers::parse("https://dns.example.com").is_err());
  }

  #[test]
  fn a_dns_entry_with_a_newline_is_refused() {
    assert!(DnsServers::parse("8.8.8.8\nkill").is_err());
  }

  #[test]
  fn the_dns_launch_flag_is_one_comma_separated_argument() {
    let dns = DnsServers::parse("1.1.1.1,8.8.8.8").expect("parse");
    assert_eq!(
      dns.launch_flags(),
      vec!["-dns-server".to_string(), "1.1.1.1,8.8.8.8".to_string()]
    );
  }
}
