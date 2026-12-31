//! Local HTTP API and MCP server.
//!
//! An HTTP server inside the app process, on 127.0.0.1 only, off until the
//! user enables it. It serves:
//!
//! - REST under `/v1` ([`rest`]), described by `GET /v1/openapi.json`;
//! - MCP over Streamable HTTP at `POST /mcp` ([`mcp`]);
//! - nothing else. There is no CORS: a browser page cannot use it.
//!
//! Both surfaces run the same tools ([`tools`]) through one [`backend::Backend`],
//! which the app implements over its Tauri commands ([`app`]). Every request
//! needs `Authorization: Bearer <token>` except `GET /v1/health`, and every
//! request with a foreign `Host` or `Origin` is refused ([`auth`]).
//!
//! The `emufleet-mcp` binary ([`bridge`]) makes the same tools available to
//! stdio-only MCP clients by forwarding to the running app.
//!
//! Events: `api-request` carries one [`traffic::RequestRow`] per answered
//! request; `api-status` carries an [`ApiStatus`] when the server starts or
//! stops.

pub mod app;
mod apps;
pub mod auth;
pub mod backend;
pub mod bridge;
mod compat;
mod config;
mod extras;
mod folder;
mod hardware;
mod image;
mod input;
mod lifecycle;
mod macros;
pub mod mcp;
mod network;
#[cfg(test)]
mod reference;
pub mod rest;
mod screen_text;
pub mod server;
pub mod standby;
mod stateless;
pub mod tools;
pub mod traffic;

pub use config::{ApiConfig, validate_port};

use crate::config::ConfigStore;
use crate::paths;
use auth::TokenStore;
use serde::Serialize;
use server::Ctx;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;
use traffic::{RequestLog, RequestRow};

/// Arguments of the app executable that turn the API on, in the running app
/// too: a second start passes its arguments on and ends.
pub const ARG_ON: &str = "--api-on";
pub const ARG_PORT: &str = "--api-port";

pub const EVENT_API_REQUEST: &str = "api-request";
pub const EVENT_API_STATUS: &str = "api-status";

/// How long a stop waits for requests in flight before it aborts them.
const STOP_GRACE: Duration = Duration::from_secs(2);
/// The same, on app exit, where a quick quit matters more.
const EXIT_GRACE: Duration = Duration::from_millis(500);

/// Everything the UI shows about the server. Payload of `api_status` and of
/// the `api-status` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiStatus {
  pub enabled: bool,
  pub running: bool,
  pub port: u16,
  /// `http://127.0.0.1:<port>`. REST is under `/v1`.
  pub url: String,
  pub mcp_url: String,
  pub token_present: bool,
  /// The token file, owner-only. Examples read the token from it, so a
  /// copied command line holds no token.
  pub token_path: String,
  /// Why the server is not running although it is enabled, such as a port in
  /// use.
  pub error: Option<String>,
  pub requests_served: u64,
  /// RFC 3339.
  pub started_at: Option<String>,
  /// Absolute path of the `emufleet-mcp` stdio bridge, when it is installed
  /// beside this executable.
  pub bridge_path: Option<String>,
  /// Absolute path of this executable. `<app_path> --mcp-stdio` is the same
  /// bridge, for a packaged app that ships without `emufleet-mcp`.
  pub app_path: Option<String>,
  /// A tool call through the stdio bridge starts the app when it is off.
  pub launch_from_bridge: bool,
  /// AI clients use the stdio bridge, so no client config holds the token.
  pub clients_use_bridge: bool,
}

struct Running {
  port: u16,
  started_at: String,
  shutdown: oneshot::Sender<()>,
  done: mpsc::Receiver<()>,
  task: tauri::async_runtime::JoinHandle<()>,
}

impl Running {
  /// Signal shutdown, wait up to `grace` for requests in flight, then abort.
  fn stop(self, grace: Duration) {
    let _ = self.shutdown.send(());
    if self.done.recv_timeout(grace).is_err() {
      self.task.abort();
    }
    ::log::info!("local API on port {} stopped", self.port);
  }
}

/// The server's managed state.
pub struct ApiState {
  tokens: Arc<TokenStore>,
  log: Arc<RequestLog>,
  running: Mutex<Option<Running>>,
  error: Mutex<Option<String>>,
  /// Serialises start, stop and restart.
  lifecycle: tokio::sync::Mutex<()>,
}

impl ApiState {
  pub fn new() -> Self {
    Self {
      tokens: Arc::new(TokenStore::open(paths::api_token_file())),
      log: Arc::new(RequestLog::default()),
      running: Mutex::new(None),
      error: Mutex::new(None),
      lifecycle: tokio::sync::Mutex::new(()),
    }
  }

  fn set_error(&self, error: Option<String>) {
    if let Ok(mut current) = self.error.lock() {
      *current = error;
    }
  }

  fn take_running(&self) -> Option<Running> {
    self.running.lock().ok().and_then(|mut r| r.take())
  }

  /// Clears a server whose task has ended on its own.
  fn reap(&self) {
    let Ok(mut running) = self.running.lock() else {
      return;
    };
    let ended = running.as_ref().is_some_and(|r| {
      matches!(
        r.done.try_recv(),
        Ok(()) | Err(mpsc::TryRecvError::Disconnected)
      )
    });
    if ended {
      *running = None;
      drop(running);
      self.set_error(Some("The server stopped unexpectedly.".to_string()));
    }
  }

  pub fn token(&self) -> Result<String, String> {
    self.tokens.get_or_create()
  }

  pub fn rotate_token(&self) -> Result<String, String> {
    self.tokens.rotate()
  }

  pub fn recent(&self) -> Vec<RequestRow> {
    self.log.recent()
  }
}

impl Default for ApiState {
  fn default() -> Self {
    Self::new()
  }
}

fn bridge_path() -> Option<String> {
  let name = if cfg!(windows) {
    "emufleet-mcp.exe"
  } else {
    "emufleet-mcp"
  };
  let path = std::env::current_exe().ok()?.parent()?.join(name);
  path.is_file().then(|| path.to_string_lossy().into_owned())
}

pub fn status(app: &AppHandle) -> ApiStatus {
  let config = app.state::<ConfigStore>().get().api;
  let state = app.state::<ApiState>();
  state.reap();
  let (running, started_at) = state
    .running
    .lock()
    .ok()
    .and_then(|r| r.as_ref().map(|r| (r.port, r.started_at.clone())))
    .map_or((None, None), |(port, at)| (Some(port), Some(at)));
  let port = running.unwrap_or(config.port);
  ApiStatus {
    enabled: config.enabled,
    running: running.is_some(),
    port,
    url: format!("http://127.0.0.1:{port}"),
    mcp_url: format!("http://127.0.0.1:{port}/mcp"),
    token_present: state.tokens.present(),
    token_path: paths::api_token_file().to_string_lossy().into_owned(),
    error: state.error.lock().ok().and_then(|e| e.clone()),
    requests_served: state.log.served(),
    started_at,
    bridge_path: bridge_path(),
    app_path: std::env::current_exe()
      .ok()
      .map(|path| path.to_string_lossy().into_owned()),
    launch_from_bridge: config.launch_from_bridge,
    clients_use_bridge: config.clients_use_bridge,
  }
}

fn emit_status(app: &AppHandle) -> ApiStatus {
  let current = status(app);
  let _ = app.emit(EVENT_API_STATUS, &current);
  current
}

/// Bind `port` and serve on a task of its own. `make_ctx` gets the port
/// actually bound.
async fn launch(port: u16, make_ctx: impl FnOnce(u16) -> Arc<Ctx>) -> Result<Running, String> {
  let (listener, port) = server::bind(port).await?;
  let ctx = make_ctx(port);
  let (shutdown, shutdown_rx) = oneshot::channel();
  let (done_tx, done) = mpsc::channel();
  let task = tauri::async_runtime::spawn(async move {
    if let Err(e) = server::serve(listener, ctx, shutdown_rx).await {
      ::log::warn!("local API stopped with an error: {e}");
    }
    let _ = done_tx.send(());
  });
  Ok(Running {
    port,
    started_at: chrono::Utc::now().to_rfc3339(),
    shutdown,
    done,
    task,
  })
}

/// Start on the configured port. A bind failure is recorded in the status,
/// never raised.
async fn start_locked(app: &AppHandle, state: &ApiState) {
  if state.running.lock().is_ok_and(|r| r.is_some()) {
    return;
  }
  if let Err(e) = state.tokens.get_or_create() {
    state.set_error(Some(e));
    return;
  }
  let port = app.state::<ConfigStore>().get().api.port;
  let make_ctx = |port| {
    let sink_app = app.clone();
    Arc::new(Ctx {
      backend: Arc::new(app::AppBackend::new(app.clone())),
      tokens: state.tokens.clone(),
      log: state.log.clone(),
      port,
      on_request: Some(Arc::new(move |row: &RequestRow| {
        let _ = sink_app.emit(EVENT_API_REQUEST, row);
      })),
    })
  };
  match launch(port, make_ctx).await {
    Ok(running) => {
      ::log::info!("local API listening on http://127.0.0.1:{}", running.port);
      if let Ok(mut current) = state.running.lock() {
        *current = Some(running);
      }
      state.set_error(None);
    }
    Err(e) => {
      ::log::warn!("local API not started: {e}");
      state.set_error(Some(e));
    }
  }
}

async fn stop_locked(state: &ApiState) {
  if let Some(running) = state.take_running() {
    let _ = tauri::async_runtime::spawn_blocking(move || running.stop(STOP_GRACE)).await;
  }
}

/// Turn the server on or off and persist the choice.
pub async fn set_enabled(app: &AppHandle, enabled: bool) -> ApiStatus {
  let state = app.state::<ApiState>();
  {
    let _guard = state.lifecycle.lock().await;
    app
      .state::<ConfigStore>()
      .update(|cfg| cfg.api.enabled = enabled);
    if enabled {
      start_locked(app, &state).await;
    } else {
      stop_locked(&state).await;
      state.set_error(None);
    }
  }
  emit_status(app)
}

/// Change the port, and move a running server to it.
pub async fn set_port(app: &AppHandle, port: u16) -> Result<ApiStatus, String> {
  let port = validate_port(port)?;
  let state = app.state::<ApiState>();
  {
    let _guard = state.lifecycle.lock().await;
    let config = app.state::<ConfigStore>();
    config.update(|cfg| cfg.api.port = port);
    if config.get().api.enabled {
      stop_locked(&state).await;
      start_locked(app, &state).await;
    }
  }
  Ok(emit_status(app))
}

/// Change how AI clients reach the app: whether the bridge may start it, and
/// whether every client uses the bridge.
pub fn set_bridge_options(
  app: &AppHandle,
  launch_from_bridge: Option<bool>,
  clients_use_bridge: Option<bool>,
) -> ApiStatus {
  app.state::<ConfigStore>().update(|cfg| {
    if let Some(launch) = launch_from_bridge {
      cfg.api.launch_from_bridge = launch;
    }
    if let Some(bridge) = clients_use_bridge {
      cfg.api.clients_use_bridge = bridge;
    }
  });
  emit_status(app)
}

/// The token, created on first use.
pub fn reveal_token(app: &AppHandle) -> Result<String, String> {
  let state = app.state::<ApiState>();
  let existed = state.tokens.present();
  let token = state.token()?;
  if !existed {
    emit_status(app);
  }
  Ok(token)
}

/// Replace the token. The running server refuses the old one at once.
pub fn rotate_token(app: &AppHandle) -> Result<String, String> {
  let token = app.state::<ApiState>().rotate_token()?;
  emit_status(app);
  Ok(token)
}

/// What a command line that turns the API on asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
  port: Option<u16>,
}

/// Pure.
fn asked(argv: &[String]) -> Option<Asked> {
  if !argv.iter().skip(1).any(|arg| arg == ARG_ON) {
    return None;
  }
  let port = argv
    .iter()
    .find_map(|arg| arg.strip_prefix(ARG_PORT)?.strip_prefix('='))
    .and_then(|port| port.parse().ok())
    .and_then(|port| validate_port(port).ok());
  Some(Asked { port })
}

/// Do what a second start's command line asks of the running app. False when
/// it asks nothing of the API.
pub fn apply_args(app: &AppHandle, argv: &[String]) -> bool {
  let Some(asked) = asked(argv) else {
    return false;
  };
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    if let Some(port) = asked.port
      && let Err(error) = set_port(&app, port).await
    {
      ::log::warn!("command line port: {error}");
    }
    set_enabled(&app, true).await;
    crate::integrations::refresh(&app, crate::integrations::Reason::Enabled).await;
  });
  true
}

/// Turn the API off for a request that came in through it. The server lets
/// the answer go out before it stops.
pub fn turn_off(app: &AppHandle) {
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    set_enabled(&app, false).await;
  });
}

/// The same for the first start, before [`start_if_enabled`].
pub fn apply_args_at_start(app: &AppHandle, argv: &[String]) {
  if let Some(asked) = asked(argv) {
    app.state::<ConfigStore>().update(|config| {
      config.api.enabled = true;
      config.api.port = asked.port.unwrap_or(config.api.port);
    });
  }
}

/// Start the server at launch when the user left it enabled.
pub fn start_if_enabled(app: &AppHandle) {
  if !app.state::<ConfigStore>().get().api.enabled {
    return;
  }
  let app = app.clone();
  tauri::async_runtime::spawn(async move {
    let state = app.state::<ApiState>();
    {
      let _guard = state.lifecycle.lock().await;
      start_locked(&app, &state).await;
    }
    emit_status(&app);
  });
}

/// Stop the server on app exit. Synchronous and idempotent.
pub fn shutdown(app: &AppHandle) {
  if let Some(state) = app.try_state::<ApiState>()
    && let Some(running) = state.take_running()
  {
    running.stop(EXIT_GRACE);
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use server::tests::FakeBackend;

  fn fake_ctx(dir: &std::path::Path) -> impl FnOnce(u16) -> Arc<Ctx> {
    let tokens = Arc::new(TokenStore::open(dir.join("api-token")));
    tokens.get_or_create().expect("token");
    move |port| {
      Arc::new(Ctx {
        backend: Arc::new(FakeBackend::default()),
        tokens,
        log: Arc::new(RequestLog::default()),
        port,
        on_request: None,
      })
    }
  }

  #[tokio::test]
  async fn a_launched_server_answers_and_stops() {
    let dir = tempfile::tempdir().expect("tempdir");
    let running = launch(0, fake_ctx(dir.path())).await.expect("launch");
    let url = format!("http://127.0.0.1:{}/v1/health", running.port);
    let client = server::tests::TestServer::client();
    assert_eq!(client.get(&url).send().await.expect("send").status(), 200);

    tokio::task::spawn_blocking(move || running.stop(STOP_GRACE))
      .await
      .expect("stop");
    assert!(
      client.get(&url).send().await.is_err(),
      "nothing listens after a stop"
    );
  }

  #[test]
  fn the_command_line_turns_the_api_on() {
    let argv = |list: &[&str]| -> Vec<String> { list.iter().map(ToString::to_string).collect() };
    assert_eq!(asked(&argv(&["emufleet"])), None);
    assert_eq!(asked(&argv(&["emufleet", "--api-port=50000"])), None);
    assert_eq!(
      asked(&argv(&["emufleet", "--api-on", "--api-port=50000"])),
      Some(Asked { port: Some(50000) })
    );
    assert_eq!(
      asked(&argv(&["emufleet", "--api-on", "--api-port=80"])),
      Some(Asked { port: None }),
      "a reserved port is left out"
    );
  }

  #[tokio::test]
  async fn a_port_in_use_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_held, port) = server::bind(0).await.expect("bind");
    let error = launch(port, fake_ctx(dir.path()))
      .await
      .err()
      .expect("the port is taken");
    assert!(error.contains("in use"), "{error}");
  }
}
