//! `emufleet-mcp`: an MCP server on stdio that forwards to the running app.
//!
//! Reads newline-delimited JSON-RPC from stdin, POSTs each message to
//! `http://127.0.0.1:<port>/mcp` with the bearer token, and writes each reply
//! to stdout on one line. The port comes from `config.json` and the token from
//! the token file, both re-read for every message, so a port change or a
//! rotated token needs no restart of the client, and no client config holds
//! the token. While the app is off, [`super::standby`] answers. It opens no
//! window and changes no file.

use super::auth;
use super::config::DEFAULT_PORT;
use super::mcp::{PROTOCOL_HEADER, SESSION_HEADER};
use super::{standby, stateless};
use crate::paths;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

const NOT_PROVEN: &str = "The program on EmuFleet's port did not prove that it holds the \
EmuFleet token, so the token was not sent. Another program may use the port, or EmuFleet keeps \
its data in another folder.";
const TOKEN_REFUSED: &str =
  "EmuFleet refused the API token. It may have been rotated; restart the MCP client.";

/// JSON-RPC server-error codes this bridge uses for transport failures.
const UNREACHABLE: i64 = -32000;
const REFUSED: i64 = -32001;
const PARSE_ERROR: i64 = -32700;

/// Where the running app listens, where its token is, and whether a tool
/// call may start the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
  /// `http://127.0.0.1:<port>`.
  pub base: String,
  pub token_file: PathBuf,
  pub launch: bool,
}

impl Endpoint {
  /// The app's data root is the first candidate holding a token file.
  pub fn locate() -> Self {
    let roots = paths::data_root_candidates();
    let root = roots
      .iter()
      .find(|root| root.join(paths::API_TOKEN_FILE_NAME).is_file())
      .or(roots.first())
      .cloned()
      .unwrap_or_default();
    Self::in_root(&root)
  }

  pub fn in_root(root: &Path) -> Self {
    let api = std::fs::read_to_string(root.join("config.json"))
      .ok()
      .and_then(|text| serde_json::from_str::<Value>(&text).ok())
      .map(|config| config["api"].clone())
      .unwrap_or_default();
    let port = api["port"]
      .as_u64()
      .and_then(|port| u16::try_from(port).ok())
      .unwrap_or(DEFAULT_PORT);
    let on = |key: &str| api[key].as_bool() == Some(true);
    Self {
      base: format!("http://127.0.0.1:{port}"),
      token_file: root.join(paths::API_TOKEN_FILE_NAME),
      launch: on("enabled") && on("launch_from_bridge"),
    }
  }

  fn mcp_url(&self) -> String {
    format!("{}/mcp", self.base)
  }

  fn health_url(&self) -> String {
    format!("{}/v1/health", self.base)
  }
}

/// What the bridge remembers between messages.
#[derive(Default)]
pub struct Session {
  id: Mutex<Option<String>>,
  protocol: Mutex<Option<String>>,
  /// The address and token hash of a server that proved it holds the token.
  proven: Mutex<Option<(String, Vec<u8>)>>,
}

impl Session {
  fn proven_key(endpoint: &Endpoint, token: &str) -> (String, Vec<u8>) {
    (
      endpoint.base.clone(),
      Sha256::digest(token.as_bytes()).to_vec(),
    )
  }

  /// Whether the server at `endpoint` holds `token`. Asked once per address
  /// and token; the token is never sent to a server that cannot prove it.
  pub async fn trust(&self, client: &reqwest::Client, endpoint: &Endpoint, token: &str) -> Trust {
    let key = Self::proven_key(endpoint, token);
    if self.proven.lock().is_ok_and(|p| p.as_ref() == Some(&key)) {
      return Trust::Proven;
    }
    let Ok(nonce) = (0..4)
      .map(|_| getrandom::u64().map(|n| format!("{n:016x}")))
      .collect::<Result<String, _>>()
    else {
      return Trust::Unproven;
    };
    let answer = client
      .get(format!("{}/v1/proof?nonce={nonce}", endpoint.base))
      .send()
      .await;
    let Ok(response) = answer else {
      return Trust::NoServer;
    };
    let body: Value = response.json().await.unwrap_or_default();
    let expected = auth::proof(token, &nonce);
    let proven = body["proof"]
      .as_str()
      .is_some_and(|proof| auth::constant_time_eq(proof.as_bytes(), expected.as_bytes()));
    if !proven {
      return Trust::Unproven;
    }
    if let Ok(mut current) = self.proven.lock() {
      *current = Some(key);
    }
    Trust::Proven
  }

  fn forget_proof(&self) {
    if let Ok(mut current) = self.proven.lock() {
      *current = None;
    }
  }
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
  json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// An error reply for every request in `message`. Notifications get none.
fn failure(message: &Value, code: i64, text: &str) -> Option<String> {
  let reply = |m: &Value| {
    let id = m.get("id")?;
    m.get("method")?;
    Some(rpc_error(id, code, text))
  };
  match message {
    Value::Array(batch) => {
      let replies: Vec<Value> = batch.iter().filter_map(reply).collect();
      (!replies.is_empty()).then(|| Value::Array(replies).to_string())
    }
    single => reply(single).map(|v| v.to_string()),
  }
}

/// Forward one line. Returns the line to write to stdout, if any.
pub async fn forward(
  client: &reqwest::Client,
  endpoint: &Endpoint,
  session: &Session,
  line: &str,
) -> Option<String> {
  let message: Value = match serde_json::from_str(line) {
    Ok(message) => message,
    Err(e) => {
      return Some(rpc_error(&Value::Null, PARSE_ERROR, &format!("Parse error: {e}")).to_string());
    }
  };
  if let Posted::Reply(reply) = post(client, endpoint, session, line, &message).await {
    return reply;
  }
  if endpoint.launch
    && standby::calls_a_tool(&message)
    && standby::start_app(client, &endpoint.health_url()).await
    && let Posted::Reply(reply) = post(client, endpoint, session, line, &message).await
  {
    return reply;
  }
  let (reply, agreed) = standby::reply(&message);
  if let Some(version) = agreed
    && let Ok(mut current) = session.protocol.lock()
  {
    *current = Some(version.to_string());
  }
  reply
}

pub enum Trust {
  Proven,
  /// Nothing listens on the port.
  NoServer,
  /// Something answers but cannot prove it holds the token.
  Unproven,
}

/// What a POST to the app gave.
enum Posted {
  /// The app answered: the line to write, if any.
  Reply(Option<String>),
  /// No app answers, or it has no token yet.
  Off,
}

async fn post(
  client: &reqwest::Client,
  endpoint: &Endpoint,
  session: &Session,
  line: &str,
  message: &Value,
) -> Posted {
  let Some(token) = auth::read_token(&endpoint.token_file) else {
    return Posted::Off;
  };
  match session.trust(client, endpoint, &token).await {
    Trust::Proven => {}
    Trust::NoServer => return Posted::Off,
    Trust::Unproven => return Posted::Reply(failure(message, REFUSED, NOT_PROVEN)),
  }
  let mut request = client
    .post(endpoint.mcp_url())
    .bearer_auth(token)
    .header("content-type", "application/json")
    .header("accept", "application/json, text/event-stream")
    .body(line.to_string());
  if let Some(id) = session.id.lock().ok().and_then(|s| s.clone()) {
    request = request.header(SESSION_HEADER, id);
  }
  let own = stateless::headers_for(message);
  if own.is_empty()
    && let Some(version) = session.protocol.lock().ok().and_then(|p| p.clone())
  {
    request = request.header(PROTOCOL_HEADER, version);
  }
  for (name, value) in own {
    request = request.header(name, value);
  }
  let Ok(response) = request.send().await else {
    return Posted::Off;
  };
  if let Some(id) = response
    .headers()
    .get(SESSION_HEADER)
    .and_then(|v| v.to_str().ok())
    && let Ok(mut current) = session.id.lock()
  {
    *current = Some(id.to_string());
  }
  let status = response.status();
  if status == reqwest::StatusCode::UNAUTHORIZED {
    session.forget_proof();
    return Posted::Reply(failure(message, REFUSED, TOKEN_REFUSED));
  }
  let text = response.text().await.unwrap_or_default();
  let Ok(reply) = serde_json::from_str::<Value>(&text) else {
    if status.is_success() {
      return Posted::Reply(None);
    }
    return Posted::Reply(failure(
      message,
      UNREACHABLE,
      &format!("EmuFleet answered HTTP {}.", status.as_u16()),
    ));
  };
  if let Some(version) = reply["result"]["protocolVersion"].as_str()
    && let Ok(mut current) = session.protocol.lock()
  {
    *current = Some(version.to_string());
  }
  Posted::Reply(Some(reply.to_string()))
}

async fn serve_stdio() -> ExitCode {
  let client = match reqwest::Client::builder().no_proxy().build() {
    Ok(client) => client,
    Err(e) => {
      eprintln!("emufleet-mcp: could not build an HTTP client: {e}");
      return ExitCode::FAILURE;
    }
  };
  let client = Arc::new(client);
  let session = Arc::new(Session::default());
  let (tx, mut rx) = mpsc::unbounded_channel::<String>();
  let writer = tokio::spawn(async move {
    let mut stdout = tokio::io::stdout();
    while let Some(line) = rx.recv().await {
      if stdout.write_all(line.as_bytes()).await.is_err()
        || stdout.write_all(b"\n").await.is_err()
        || stdout.flush().await.is_err()
      {
        break;
      }
    }
  });

  // Each message runs on its own task, so a long tool call does not hold up a
  // ping. Replies may therefore leave out of order, which JSON-RPC allows.
  let mut tasks = tokio::task::JoinSet::new();
  let mut lines = BufReader::new(tokio::io::stdin()).lines();
  while let Ok(Some(line)) = lines.next_line().await {
    if line.trim().is_empty() {
      continue;
    }
    let (client, session, tx) = (client.clone(), session.clone(), tx.clone());
    tasks.spawn(async move {
      let endpoint = Endpoint::locate();
      if let Some(reply) = forward(&client, &endpoint, &session, &line).await {
        let _ = tx.send(reply);
      }
    });
  }
  while tasks.join_next().await.is_some() {}
  drop(tx);
  let _ = writer.await;
  ExitCode::SUCCESS
}

/// Entry point of the `emufleet-mcp` binary. `--convoy` plays the convoy in a
/// terminal instead; nothing else changes the stdio bridge.
pub fn run() -> ExitCode {
  if std::env::args().skip(1).any(|arg| arg == "--convoy") {
    return crate::eggs::convoy::run();
  }
  match tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
  {
    Ok(runtime) => runtime.block_on(serve_stdio()),
    Err(e) => {
      eprintln!("emufleet-mcp: could not start: {e}");
      ExitCode::FAILURE
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::api::server::tests::TestServer;

  fn endpoint_for(server: &TestServer, dir: &Path) -> Endpoint {
    let token_file = dir.join(paths::API_TOKEN_FILE_NAME);
    auth::write_token(&token_file, &server.token).expect("token");
    Endpoint {
      base: server.base.clone(),
      token_file,
      launch: false,
    }
  }

  #[test]
  fn the_port_comes_from_config_or_the_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
      Endpoint::in_root(dir.path()).mcp_url(),
      format!("http://127.0.0.1:{DEFAULT_PORT}/mcp")
    );
    std::fs::write(
      dir.path().join("config.json"),
      r#"{"sdk_path":null,"api":{"enabled":true,"port":50123,"launch_from_bridge":true}}"#,
    )
    .expect("write");
    let endpoint = Endpoint::in_root(dir.path());
    assert_eq!(endpoint.mcp_url(), "http://127.0.0.1:50123/mcp");
    assert!(endpoint.launch);
  }

  #[test]
  fn failures_answer_requests_only() {
    let request = json!({ "jsonrpc": "2.0", "id": 7, "method": "ping" });
    let reply: Value =
      serde_json::from_str(&failure(&request, REFUSED, TOKEN_REFUSED).expect("reply"))
        .expect("json");
    assert_eq!(reply["id"], 7);
    assert_eq!(reply["error"]["message"], TOKEN_REFUSED);

    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(failure(&note, REFUSED, TOKEN_REFUSED), None);

    let batch = json!([request, note]);
    let replies: Value =
      serde_json::from_str(&failure(&batch, REFUSED, TOKEN_REFUSED).expect("reply")).expect("json");
    assert_eq!(replies.as_array().expect("array").len(), 1);
  }

  #[tokio::test]
  async fn the_bridge_forwards_and_keeps_the_session() {
    let server = TestServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let endpoint = endpoint_for(&server, dir.path());
    let client = TestServer::client();
    let session = Session::default();

    let init = forward(
      &client,
      &endpoint,
      &session,
      r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    )
    .await
    .expect("reply");
    assert!(!init.contains('\n'), "one line per message");
    let init: Value = serde_json::from_str(&init).expect("json");
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(session.id.lock().expect("lock").is_some());
    assert_eq!(
      session.protocol.lock().expect("lock").as_deref(),
      Some("2025-06-18")
    );

    let note = forward(
      &client,
      &endpoint,
      &session,
      r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
    )
    .await;
    assert_eq!(note, None, "a notification gets no reply");

    let list: Value = serde_json::from_str(
      &forward(
        &client,
        &endpoint,
        &session,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
      )
      .await
      .expect("reply"),
    )
    .expect("json");
    assert_eq!(
      list["result"]["tools"].as_array().expect("tools").len(),
      crate::api::tools::TOOLS.len()
    );
  }

  #[tokio::test]
  async fn with_the_app_off_the_bridge_answers_and_tool_calls_say_why() {
    let dir = tempfile::tempdir().expect("tempdir");
    let client = TestServer::client();
    let session = Session::default();
    let ask = |endpoint: Endpoint, line: &'static str| {
      let (client, session) = (&client, &session);
      async move {
        serde_json::from_str::<Value>(
          &forward(client, &endpoint, session, line)
            .await
            .expect("reply"),
        )
        .expect("json")
      }
    };

    let no_token = Endpoint {
      base: "http://127.0.0.1:9".into(),
      token_file: dir.path().join("absent"),
      launch: false,
    };
    let init = ask(
      no_token.clone(),
      r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
    )
    .await;
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
      session.protocol.lock().expect("lock").as_deref(),
      Some("2025-06-18")
    );

    // A port that was free a moment ago, so nothing answers on it.
    let (listener, port) = crate::api::server::bind(0).await.expect("bind");
    drop(listener);
    let token_file = dir.path().join("token");
    auth::write_token(&token_file, "t").expect("token");
    let dead = Endpoint {
      base: format!("http://127.0.0.1:{port}"),
      token_file,
      launch: false,
    };
    let list = ask(
      dead.clone(),
      r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
    )
    .await;
    assert_eq!(list["id"], 3);
    assert_eq!(
      list["result"]["tools"].as_array().expect("tools").len(),
      crate::api::tools::TOOLS.len()
    );
    let call = ask(
      dead,
      r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_devices"}}"#,
    )
    .await;
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(call["result"]["content"][0]["text"], standby::APP_OFF);
  }

  #[tokio::test]
  async fn a_server_that_cannot_prove_the_token_never_receives_it() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
      .await
      .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = seen.clone();
    tokio::spawn(async move {
      while let Ok((mut stream, _)) = listener.accept().await {
        let log = log.clone();
        tokio::spawn(async move {
          use tokio::io::AsyncReadExt;
          let mut buf = vec![0u8; 8192];
          let n = stream.read(&mut buf).await.unwrap_or(0);
          log
            .lock()
            .expect("log")
            .push(String::from_utf8_lossy(&buf[..n]).into_owned());
          let body = r#"{"proof":"0000"}"#;
          let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
          );
          let _ = stream.write_all(reply.as_bytes()).await;
        });
      }
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let token_file = dir.path().join("token");
    auth::write_token(&token_file, "secret-token-value").expect("token");
    let endpoint = Endpoint {
      base: format!("http://127.0.0.1:{port}"),
      token_file,
      launch: false,
    };
    let reply: Value = serde_json::from_str(
      &forward(
        &TestServer::client(),
        &endpoint,
        &Session::default(),
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_devices"}}"#,
      )
      .await
      .expect("reply"),
    )
    .expect("json");
    assert_eq!(reply["error"]["code"], REFUSED);
    assert_eq!(reply["error"]["message"], NOT_PROVEN);
    let seen = seen.lock().expect("log").join("\n");
    assert!(seen.contains("/v1/proof?nonce="), "{seen}");
    assert!(!seen.contains("secret-token-value"), "{seen}");
  }

  #[tokio::test]
  async fn a_wrong_token_is_reported() {
    let server = TestServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut endpoint = endpoint_for(&server, dir.path());
    endpoint.token_file = dir.path().join("stale");
    auth::write_token(&endpoint.token_file, "stale").expect("token");
    let reply: Value = serde_json::from_str(
      &forward(
        &TestServer::client(),
        &endpoint,
        &Session::default(),
        r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#,
      )
      .await
      .expect("reply"),
    )
    .expect("json");
    assert_eq!(reply["error"]["code"], REFUSED);
  }
}
