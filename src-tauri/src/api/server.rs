//! The HTTP server: routes, the request guard, binding and shutdown.
//!
//! Every request passes [`guard`] first. It refuses a foreign `Host` or
//! `Origin` with 403 and a missing or wrong token with 401, except on
//! `/v1/health`. It then times the request and records one row in the log.

use super::auth::{self, TokenStore};
use super::backend::{ApiError, Backend};
use super::traffic::{RequestLog, RequestRow};
use super::{mcp, rest};
use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// Largest request body accepted. APKs are installed by host path, never
/// uploaded, so nothing needs more.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Called with each logged row, to emit it as an event.
pub type RowSink = Arc<dyn Fn(&RequestRow) + Send + Sync>;

/// Everything a request handler can reach.
pub struct Ctx {
  pub backend: Arc<dyn Backend>,
  pub tokens: Arc<TokenStore>,
  pub log: Arc<RequestLog>,
  /// The port actually bound. The Host and Origin checks compare against it.
  pub port: u16,
  pub on_request: Option<RowSink>,
}

/// The MCP tool a `tools/call` ran, attached to its response for the log.
#[derive(Clone)]
pub struct ToolTag(pub String);

/// A JSON response with a status.
pub fn json_response(status: u16, body: &serde_json::Value) -> Response {
  let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
  let mut response = (status, body.to_string()).into_response();
  response.headers_mut().insert(
    header::CONTENT_TYPE,
    HeaderValue::from_static("application/json"),
  );
  response
}

pub fn error_response(error: &ApiError) -> Response {
  json_response(error.status, &error.to_json())
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
  headers.get(name).and_then(|v| v.to_str().ok())
}

/// Host, Origin, then token. `Some` is the refusal to send.
fn refusal(ctx: &Ctx, req: &Request) -> Option<Response> {
  let headers = req.headers();
  if !auth::host_allowed(header_str(headers, header::HOST), ctx.port) {
    return Some(error_response(&ApiError::new(
      403,
      "forbidden",
      "The Host header must be 127.0.0.1 or localhost with this server's port.",
    )));
  }
  if headers.contains_key(header::ORIGIN)
    && !auth::origin_allowed(header_str(headers, header::ORIGIN), ctx.port)
  {
    return Some(error_response(&ApiError::new(
      403,
      "forbidden",
      "Cross-origin requests are not allowed.",
    )));
  }
  if matches!(req.uri().path(), "/v1/health" | "/v1/proof") {
    return None;
  }
  let presented = header_str(headers, header::AUTHORIZATION).and_then(auth::bearer);
  if presented.is_some_and(|token| ctx.tokens.verify(token)) {
    return None;
  }
  let mut response = error_response(&ApiError::new(
    401,
    "unauthorized",
    "Send the EmuFleet API token as: Authorization: Bearer <token>.",
  ));
  response
    .headers_mut()
    .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
  Some(response)
}

async fn guard(State(ctx): State<Arc<Ctx>>, req: Request, next: Next) -> Response {
  let started = Instant::now();
  let method = req.method().to_string();
  let path = req.uri().path().to_string();
  let response = match refusal(&ctx, &req) {
    None => next.run(req).await,
    Some(refused) => refused,
  };
  let tool = response.extensions().get::<ToolTag>().map(|t| t.0.clone());
  let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
  let row = RequestRow::new(&method, &path, tool, response.status().as_u16(), ms);
  if let Some(sink) = &ctx.on_request {
    sink(&row);
  }
  ctx.log.record(row);
  response
}

/// Every route, behind the guard and the body limit.
pub fn router(ctx: Arc<Ctx>) -> Router {
  Router::new()
    .route("/v1/health", get(rest::health))
    .route("/v1/proof", get(rest::proof))
    .route("/v1/openapi.json", get(rest::openapi))
    .route("/v1/setup", get(rest::setup_state).post(rest::start_setup))
    .route("/v1/api/off", post(rest::api_off))
    .route(
      "/v1/devices",
      get(rest::list_devices).post(rest::create_device),
    )
    .route(
      "/v1/devices/{id}",
      get(rest::get_device).delete(rest::delete_device),
    )
    .route("/v1/devices/{id}/start", post(rest::start_device))
    .route("/v1/devices/{id}/stop", post(rest::stop_device))
    .route("/v1/devices/{id}/screenshot", post(rest::screenshot))
    .route("/v1/devices/{id}/shell", post(rest::shell))
    .route("/v1/devices/{id}/install", post(rest::install_apk))
    .route("/v1/devices/{id}/location", post(rest::set_location))
    .route(
      "/v1/devices/{id}/snapshots",
      get(rest::list_snapshots).post(rest::save_snapshot),
    )
    .route(
      "/v1/devices/{id}/snapshots/{name}/load",
      post(rest::load_snapshot),
    )
    .route("/v1/devices/{id}/logcat", get(rest::logcat))
    .route("/v1/images", get(rest::list_images))
    .route("/v1/catalog", get(rest::catalog))
    .route("/v1/routes", get(rest::list_routes).post(rest::add_proxy))
    .route("/v1/routes/import", post(rest::import_routes))
    .route("/v1/routes/{route_id}", delete(rest::delete_route))
    .route("/v1/routes/{route_id}/check", post(rest::check_route))
    .route("/v1/devices/{id}/route", post(rest::assign_route))
    .route("/v1/tools/{name}", post(rest::tool))
    .route("/v1/teapot", get(rest::teapot))
    .route(
      "/mcp",
      post(mcp::handle)
        .get(mcp::method_not_allowed)
        .delete(mcp::method_not_allowed),
    )
    .fallback(rest::not_found)
    .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
    .layer(middleware::from_fn_with_state(ctx.clone(), guard))
    .with_state(ctx)
}

/// Bind 127.0.0.1 only. Port 0 picks a free port, for tests.
pub async fn bind(port: u16) -> Result<(TcpListener, u16), String> {
  let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
  let listener = TcpListener::bind(addr).await.map_err(|e| {
    if e.kind() == std::io::ErrorKind::AddrInUse {
      format!("Port {port} is in use by another program. Choose another port.")
    } else {
      format!("Could not listen on 127.0.0.1:{port}: {e}")
    }
  })?;
  let bound = listener
    .local_addr()
    .map_err(|e| format!("Could not read the bound address: {e}"))?
    .port();
  Ok((listener, bound))
}

/// Serve until `shutdown` fires or its sender is dropped, then finish the
/// requests in flight.
pub async fn serve(
  listener: TcpListener,
  ctx: Arc<Ctx>,
  shutdown: oneshot::Receiver<()>,
) -> std::io::Result<()> {
  axum::serve(listener, router(ctx))
    .with_graceful_shutdown(async {
      let _ = shutdown.await;
    })
    .await
}

#[cfg(test)]
pub mod tests {
  use super::*;
  use crate::api::backend::Outcome;
  use crate::api::tools::Op;
  use futures_util::future::BoxFuture;
  use serde_json::{Value, json};
  use std::sync::Mutex;

  /// Answers every operation from memory. A device id of `missing` is not
  /// found; `ListImages` fails as if no SDK were installed.
  #[derive(Default)]
  pub struct FakeBackend {
    pub calls: Mutex<Vec<Op>>,
  }

  impl Backend for FakeBackend {
    fn run(&self, op: Op) -> BoxFuture<'_, Result<Outcome, ApiError>> {
      Box::pin(async move {
        if let Ok(mut calls) = self.calls.lock() {
          calls.push(op.clone());
        }
        match op {
          Op::ListDevices => Ok(Outcome::Json(
            json!([{ "id": "d1", "display_name": "Pixel" }]),
          )),
          Op::GetDevice(a) if a.device_id == "missing" => Err(ApiError::not_found(
            "No device has the id or name \"missing\".",
          )),
          Op::GetDevice(a) => Ok(Outcome::Json(json!({ "id": a.device_id }))),
          Op::ListImages => Err(ApiError::unavailable("No Android SDK is installed yet.")),
          Op::Screenshot(_) => Ok(Outcome::Image {
            base64: "iVBORw0KGgo=".into(),
            mime: "image/png",
            details: json!({ "width": 1, "height": 1 }),
          }),
          other => Ok(Outcome::Json(json!({ "ran": format!("{other:?}") }))),
        }
      })
    }
  }

  pub struct TestServer {
    pub base: String,
    pub port: u16,
    pub token: String,
    pub backend: Arc<FakeBackend>,
    pub log: Arc<RequestLog>,
    shutdown: Option<oneshot::Sender<()>>,
    _dir: tempfile::TempDir,
  }

  impl Drop for TestServer {
    fn drop(&mut self) {
      if let Some(tx) = self.shutdown.take() {
        let _ = tx.send(());
      }
    }
  }

  impl TestServer {
    pub async fn start() -> Self {
      let dir = tempfile::tempdir().expect("tempdir");
      let tokens = Arc::new(TokenStore::open(dir.path().join("api-token")));
      let token = tokens.get_or_create().expect("token");
      let (listener, port) = bind(0).await.expect("bind");
      let backend = Arc::new(FakeBackend::default());
      let log = Arc::new(RequestLog::default());
      let ctx = Arc::new(Ctx {
        backend: backend.clone(),
        tokens,
        log: log.clone(),
        port,
        on_request: None,
      });
      let (tx, rx) = oneshot::channel();
      tokio::spawn(serve(listener, ctx, rx));
      Self {
        base: format!("http://127.0.0.1:{port}"),
        port,
        token,
        backend,
        log,
        shutdown: Some(tx),
        _dir: dir,
      }
    }

    pub fn client() -> reqwest::Client {
      reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
    }

    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
      Self::client()
        .get(format!("{}{path}", self.base))
        .bearer_auth(&self.token)
    }

    pub fn post(&self, path: &str, body: &Value) -> reqwest::RequestBuilder {
      Self::client()
        .post(format!("{}{path}", self.base))
        .bearer_auth(&self.token)
        .header("content-type", "application/json")
        .body(body.to_string())
    }
  }

  #[tokio::test]
  async fn the_server_binds_loopback_only() {
    let (listener, port) = bind(0).await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    assert!(addr.ip().is_loopback());
    assert_eq!(addr.port(), port);
    assert_ne!(port, 0);
  }

  /// Manual smoke test with curl or the `emufleet-mcp` binary. Serves the fake
  /// backend for `EMUFLEET_SMOKE_SECS` (default 60) and writes `api-token` and
  /// `config.json` into `EMUFLEET_SMOKE_DIR`, so the bridge finds it with
  /// `EMUFLEET_DATA_DIR` set to the same folder.
  #[tokio::test]
  #[ignore = "manual: serves until a deadline"]
  async fn smoke_serve() {
    let dir = std::path::PathBuf::from(
      std::env::var("EMUFLEET_SMOKE_DIR").expect("set EMUFLEET_SMOKE_DIR"),
    );
    let secs: u64 = std::env::var("EMUFLEET_SMOKE_SECS")
      .ok()
      .and_then(|s| s.parse().ok())
      .unwrap_or(60);
    let tokens = Arc::new(TokenStore::open(dir.join("api-token")));
    tokens.get_or_create().expect("token");
    let (listener, port) = bind(0).await.expect("bind");
    std::fs::write(
      dir.join("config.json"),
      json!({ "api": { "enabled": true, "port": port } }).to_string(),
    )
    .expect("config");
    let ctx = Arc::new(Ctx {
      backend: Arc::new(FakeBackend::default()),
      tokens,
      log: Arc::new(RequestLog::default()),
      port,
      on_request: Some(Arc::new(|row: &RequestRow| {
        println!("{}", serde_json::to_string(row).unwrap_or_default());
      })),
    });
    let (tx, rx) = oneshot::channel();
    println!("listening on 127.0.0.1:{port}");
    let server = tokio::spawn(serve(listener, ctx, rx));
    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
    let _ = tx.send(());
    let _ = server.await;
  }

  #[tokio::test]
  async fn a_taken_port_is_an_error_not_a_panic() {
    let (_held, port) = bind(0).await.expect("bind");
    let error = bind(port).await.expect_err("second bind fails");
    assert!(error.contains(&port.to_string()), "{error}");
  }

  #[tokio::test]
  async fn health_needs_no_token_and_says_little() {
    let server = TestServer::start().await;
    let response = TestServer::client()
      .get(format!("{}/v1/health", server.base))
      .send()
      .await
      .expect("send");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json");
    let mut keys: Vec<String> = body.as_object().expect("object").keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, ["ok", "version"]);
  }

  #[tokio::test]
  async fn the_proof_shows_the_token_is_held_without_sending_it() {
    let server = TestServer::start().await;
    let nonce = "ab".repeat(32);
    let response = TestServer::client()
      .get(format!("{}/v1/proof?nonce={nonce}", server.base))
      .send()
      .await
      .expect("send");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["proof"], auth::proof(&server.token, &nonce));
    assert!(!body.to_string().contains(&server.token));
    let short = TestServer::client()
      .get(format!("{}/v1/proof?nonce=abc", server.base))
      .send()
      .await
      .expect("send");
    assert_eq!(short.status(), 400);
  }

  #[tokio::test]
  async fn every_other_route_needs_the_token() {
    let server = TestServer::start().await;
    let client = TestServer::client();
    let url = format!("{}/v1/devices", server.base);

    let none = client.get(&url).send().await.expect("send");
    assert_eq!(none.status(), 401);
    assert_eq!(
      none
        .headers()
        .get("www-authenticate")
        .map(|v| v.to_str().unwrap_or("")),
      Some("Bearer")
    );
    let wrong = client
      .get(&url)
      .bearer_auth("0".repeat(64))
      .send()
      .await
      .expect("send");
    assert_eq!(wrong.status(), 401);
    let basic = client
      .get(&url)
      .header("authorization", format!("Basic {}", server.token))
      .send()
      .await
      .expect("send");
    assert_eq!(basic.status(), 401);
    let mcp = client
      .post(format!("{}/mcp", server.base))
      .body("{}")
      .send()
      .await
      .expect("send");
    assert_eq!(mcp.status(), 401);
    assert!(
      server.backend.calls.lock().expect("calls").is_empty(),
      "nothing ran without the token"
    );

    let ok = server.get("/v1/devices").send().await.expect("send");
    assert_eq!(ok.status(), 200);
  }

  #[tokio::test]
  async fn a_foreign_host_is_refused_even_with_the_token() {
    let server = TestServer::start().await;
    for host in [
      "evil.example".to_string(),
      format!("evil.example:{}", server.port),
      "127.0.0.1:1".to_string(),
    ] {
      let response = server
        .get("/v1/devices")
        .header("host", host.as_str())
        .send()
        .await
        .expect("send");
      assert_eq!(response.status(), 403, "{host}");
    }
    let health = TestServer::client()
      .get(format!("{}/v1/health", server.base))
      .header("host", "evil.example")
      .send()
      .await
      .expect("send");
    assert_eq!(health.status(), 403, "health is still Host-checked");
    let localhost = server
      .get("/v1/devices")
      .header("host", format!("localhost:{}", server.port))
      .send()
      .await
      .expect("send");
    assert_eq!(localhost.status(), 200);
  }

  #[tokio::test]
  async fn a_foreign_origin_is_refused_even_with_the_token() {
    let server = TestServer::start().await;
    for origin in ["http://evil.example", "null", "http://localhost:3000"] {
      let response = server
        .get("/v1/devices")
        .header("origin", origin)
        .send()
        .await
        .expect("send");
      assert_eq!(response.status(), 403, "{origin}");
      assert!(
        response
          .headers()
          .get("access-control-allow-origin")
          .is_none(),
        "no CORS"
      );
    }
    let same = server
      .get("/v1/devices")
      .header("origin", format!("http://127.0.0.1:{}", server.port))
      .send()
      .await
      .expect("send");
    assert_eq!(same.status(), 200);
  }

  #[tokio::test]
  async fn an_oversized_body_is_refused() {
    let server = TestServer::start().await;
    let big = json!({ "command": "x".repeat(MAX_BODY_BYTES + 10) });
    let response = server
      .post("/v1/devices/d1/shell", &big)
      .send()
      .await
      .expect("send");
    assert_eq!(response.status(), 413);
  }

  #[tokio::test]
  async fn every_request_is_logged_without_its_body() {
    let server = TestServer::start().await;
    let _ = server
      .post(
        "/v1/devices/d1/shell?secret=1",
        &json!({ "command": "echo hunter2" }),
      )
      .send()
      .await
      .expect("send");
    let _ = TestServer::client()
      .get(format!("{}/v1/devices", server.base))
      .send()
      .await
      .expect("send");
    let rows = server.log.recent();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].method, "POST");
    assert_eq!(rows[0].path, "/v1/devices/d1/shell");
    assert_eq!(rows[0].status, 200);
    assert_eq!(rows[1].status, 401);
    let dump = serde_json::to_string(&rows).expect("serialise");
    assert!(!dump.contains("hunter2"));
    assert!(!dump.contains("secret"));
    assert!(!dump.contains(&server.token));
  }
}
