//! MCP over Streamable HTTP, JSON responses only.
//!
//! `POST /mcp` takes one JSON-RPC 2.0 message (or a batch, for 2025-03-26
//! clients) and answers with `application/json`. Notifications and client
//! responses get `202 Accepted` with no body. `GET /mcp` is 405: the server
//! never opens an SSE stream, because it has nothing to push.
//!
//! The server keeps no per-session state. `initialize` issues an
//! `Mcp-Session-Id` because clients expect one; later requests may send it or
//! omit it, and an unknown one is not an error.

use super::backend::{ApiError, Outcome};
use super::server::{Ctx, ToolTag, json_response};
use super::stateless;
use super::tools::{self, ParseError, TOOLS};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::Arc;

/// The revisions that open with `initialize`, newest first. The first entry is
/// what an unknown request is answered with. [`stateless`] has the newer one.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
  &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const LATEST_PROTOCOL_VERSION: &str = SUPPORTED_PROTOCOL_VERSIONS[0];

pub const SESSION_HEADER: &str = "mcp-session-id";
pub const PROTOCOL_HEADER: &str = "mcp-protocol-version";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;

const INSTRUCTIONS: &str = "EmuFleet runs Android apps on this computer. Call list_computer_apps \
first. While ready is false, ask the user to accept Google's Android SDK license, then call \
set_up_computer_apps. app_id takes an app id or a name. open_computer_app before \
control_computer_app and screenshot_computer_app.";

/// The client's version when this server speaks it, else the newest one.
pub fn negotiate(requested: Option<&str>) -> &'static str {
  requested
    .and_then(|r| SUPPORTED_PROTOCOL_VERSIONS.iter().find(|v| **v == r))
    .copied()
    .unwrap_or(LATEST_PROTOCOL_VERSION)
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
  json!({
    "jsonrpc": "2.0",
    "id": id,
    "error": { "code": code, "message": message.into() },
  })
}

fn success(id: Value, result: Value) -> Value {
  json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// What one message produced.
#[derive(Debug)]
struct Handled {
  reply: Option<Value>,
  /// The HTTP status of the answer to a lone message.
  status: u16,
  tool: Option<String>,
  initialized: bool,
}

impl Default for Handled {
  fn default() -> Self {
    Self {
      reply: None,
      status: 200,
      tool: None,
      initialized: false,
    }
  }
}

pub(super) fn server_info() -> Value {
  json!({
    "name": "emufleet",
    "title": "EmuFleet",
    "version": env!("CARGO_PKG_VERSION"),
    "websiteUrl": "https://emufleet.com",
  })
}

pub(super) fn tool_list() -> Value {
  json!({ "tools": TOOLS.iter().map(tools::Tool::to_json).collect::<Vec<_>>() })
}

pub(super) fn discovery() -> Value {
  stateless::discovery(INSTRUCTIONS)
}

pub(super) fn initialize_result(params: &Value) -> Value {
  json!({
    "protocolVersion": negotiate(params["protocolVersion"].as_str()),
    "capabilities": { "tools": { "listChanged": false } },
    "serverInfo": server_info(),
    "instructions": INSTRUCTIONS,
  })
}

fn tool_result(outcome: Result<Outcome, ApiError>) -> Value {
  match outcome {
    Ok(Outcome::Json(value)) => json!({
      "content": [{ "type": "text", "text": value.to_string() }],
      "isError": false,
    }),
    Ok(Outcome::Image {
      base64,
      mime,
      details,
    }) => json!({
      "content": [
        { "type": "image", "data": base64, "mimeType": mime },
        { "type": "text", "text": details.to_string() },
      ],
      "isError": false,
    }),
    Err(error) => tool_error(&error.message),
  }
}

pub(super) fn tool_error(message: &str) -> Value {
  json!({
    "content": [{ "type": "text", "text": message }],
    "isError": true,
  })
}

async fn call_tool(ctx: &Ctx, id: Value, params: &Value, handled: &mut Handled) -> Value {
  let Some(name) = params["name"].as_str() else {
    return error(id, INVALID_PARAMS, "tools/call needs a tool name.");
  };
  handled.tool = Some(name.to_string());
  let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
  match tools::parse(name, arguments) {
    Ok(op) => success(id, tool_result(ctx.backend.run(op).await)),
    Err(ParseError::UnknownTool(_)) => error(id, INVALID_PARAMS, format!("Unknown tool: {name}")),
    // A bad argument is a tool error, not a protocol error, so the model sees
    // the reason and can correct the call.
    Err(ParseError::Invalid(message)) => success(id, tool_error(&message)),
  }
}

async fn dispatch(ctx: &Ctx, message: Value, headers: &HeaderMap) -> Handled {
  let mut handled = Handled::default();
  let Some(fields) = message.as_object() else {
    handled.status = 400;
    handled.reply = Some(error(
      Value::Null,
      INVALID_REQUEST,
      "Expected a JSON-RPC object.",
    ));
    return handled;
  };
  let id = fields.get("id").cloned();
  if fields.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
    handled.status = 400;
    handled.reply = Some(error(
      id.unwrap_or(Value::Null),
      INVALID_REQUEST,
      "jsonrpc must be \"2.0\".",
    ));
    return handled;
  }
  let Some(method) = fields.get("method").and_then(Value::as_str) else {
    // A response to a server request. This server sends none, so drop it.
    if fields.contains_key("result") || fields.contains_key("error") {
      return handled;
    }
    handled.status = 400;
    handled.reply = Some(error(
      id.unwrap_or(Value::Null),
      INVALID_REQUEST,
      "A request needs a method.",
    ));
    return handled;
  };
  // A notification. `notifications/initialized` and `notifications/cancelled`
  // need no action from a server that keeps no state.
  let Some(id) = id else {
    return handled;
  };
  let modern = match stateless::check(&message, Some(headers)) {
    Ok(modern) => modern,
    Err(refusal) => {
      handled.status = 400;
      handled.reply = Some(refusal.to_json(&id));
      return handled;
    }
  };
  let params = fields.get("params").cloned().unwrap_or(Value::Null);
  let mut reply = match method {
    "initialize" => {
      handled.initialized = true;
      success(id, initialize_result(&params))
    }
    "server/discover" => success(id, discovery()),
    "ping" => success(id, json!({})),
    "tools/list" if modern => success(id, stateless::cacheable(tool_list())),
    "tools/list" => success(id, tool_list()),
    "tools/call" => call_tool(ctx, id, &params, &mut handled).await,
    other => {
      if modern {
        // An older client takes a 404 for a server that is gone.
        handled.status = 404;
      }
      error(
        id,
        METHOD_NOT_FOUND,
        format!("Method not found: {other}. This server has tools: tools/list and tools/call."),
      )
    }
  };
  if modern && let Some(result) = reply.get_mut("result") {
    *result = stateless::complete(result.take());
  }
  handled.reply = Some(reply);
  handled
}

fn finish(status: u16, body: Option<&Value>, tool: Option<String>, session: bool) -> Response {
  let mut response = match body {
    Some(body) => json_response(status, body),
    None => StatusCode::ACCEPTED.into_response(),
  };
  if session && let Ok(value) = HeaderValue::from_str(&uuid::Uuid::new_v4().simple().to_string()) {
    response.headers_mut().insert(SESSION_HEADER, value);
  }
  if let Some(tool) = tool {
    response.extensions_mut().insert(ToolTag(tool));
  }
  response
}

pub async fn handle(State(ctx): State<Arc<Ctx>>, headers: HeaderMap, body: Bytes) -> Response {
  let message: Value = match serde_json::from_slice(&body) {
    Ok(message) => message,
    Err(e) => {
      let body = error(Value::Null, PARSE_ERROR, format!("Parse error: {e}"));
      return finish(400, Some(&body), None, false);
    }
  };
  match message {
    Value::Array(batch) => {
      if batch.is_empty() {
        let body = error(
          Value::Null,
          INVALID_REQUEST,
          "An empty batch is not allowed.",
        );
        return finish(400, Some(&body), None, false);
      }
      let mut replies = Vec::new();
      let mut tool = None;
      let mut session = false;
      for message in batch {
        let handled = dispatch(&ctx, message, &headers).await;
        tool = tool.or(handled.tool);
        session |= handled.initialized;
        replies.extend(handled.reply);
      }
      if replies.is_empty() {
        return finish(202, None, tool, false);
      }
      finish(200, Some(&Value::Array(replies)), tool, session)
    }
    single => {
      let handled = dispatch(&ctx, single, &headers).await;
      match handled.reply {
        Some(reply) => finish(
          handled.status,
          Some(&reply),
          handled.tool,
          handled.initialized,
        ),
        None => finish(202, None, handled.tool, false),
      }
    }
  }
}

pub async fn method_not_allowed() -> Response {
  let mut response = (
    StatusCode::METHOD_NOT_ALLOWED,
    "This server sends JSON responses only. Use POST.",
  )
    .into_response();
  response
    .headers_mut()
    .insert(header::ALLOW, HeaderValue::from_static("POST"));
  response
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::api::server::tests::TestServer;

  async fn rpc(server: &TestServer, message: Value) -> (u16, HeaderMap, Value) {
    let response = server.post("/mcp", &message).send().await.expect("send");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().await.expect("body");
    let body = if text.is_empty() {
      Value::Null
    } else {
      serde_json::from_str(&text).expect("json")
    };
    (status, headers, body)
  }

  fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
  }

  #[test]
  fn protocol_versions_are_negotiated() {
    assert_eq!(negotiate(Some("2025-06-18")), "2025-06-18");
    assert_eq!(negotiate(Some("2025-03-26")), "2025-03-26");
    assert_eq!(
      negotiate(Some(LATEST_PROTOCOL_VERSION)),
      LATEST_PROTOCOL_VERSION
    );
    assert_eq!(negotiate(Some("2024-11-05")), "2024-11-05");
    assert_eq!(negotiate(Some("2024-10-07")), LATEST_PROTOCOL_VERSION);
    assert_eq!(negotiate(Some("garbage")), LATEST_PROTOCOL_VERSION);
    assert_eq!(negotiate(None), LATEST_PROTOCOL_VERSION);
  }

  #[tokio::test]
  async fn initialize_echoes_a_supported_version_and_issues_a_session() {
    let server = TestServer::start().await;
    let (status, headers, body) = rpc(
      &server,
      request(
        1,
        "initialize",
        json!({
          "protocolVersion": "2025-06-18",
          "capabilities": {},
          "clientInfo": { "name": "test", "version": "1" },
        }),
      ),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["id"], 1);
    assert_eq!(body["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(body["result"]["serverInfo"]["name"], "emufleet");
    assert_eq!(
      body["result"]["capabilities"]["tools"]["listChanged"],
      false
    );
    assert!(headers.get(SESSION_HEADER).is_some());
    assert_eq!(
      headers.get("content-type").and_then(|v| v.to_str().ok()),
      Some("application/json")
    );

    let (_, _, newer) = rpc(
      &server,
      request(2, "initialize", json!({ "protocolVersion": "2099-01-01" })),
    )
    .await;
    assert_eq!(newer["result"]["protocolVersion"], LATEST_PROTOCOL_VERSION);
  }

  #[tokio::test]
  async fn notifications_get_202_and_no_body() {
    let server = TestServer::start().await;
    let (status, _, body) = rpc(
      &server,
      json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(status, 202);
    assert!(body.is_null());
    let (status, _, _) = rpc(&server, json!({ "jsonrpc": "2.0", "id": 9, "result": {} })).await;
    assert_eq!(status, 202, "a client response is accepted and dropped");
  }

  #[tokio::test]
  async fn ping_and_tools_list_work_with_or_without_a_session() {
    let server = TestServer::start().await;
    let (_, _, pong) = rpc(&server, request(1, "ping", Value::Null)).await;
    assert_eq!(pong["result"], json!({}));

    let response = server
      .post("/mcp", &request(2, "tools/list", json!({})))
      .header(SESSION_HEADER, "not-a-session-we-issued")
      .header(PROTOCOL_HEADER, "2025-06-18")
      .send()
      .await
      .expect("send");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json");
    let tools = body["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), crate::api::tools::TOOLS.len());
    let control = tools
      .iter()
      .find(|t| t["name"] == "control_computer_app")
      .expect("control");
    assert_eq!(control["annotations"]["destructiveHint"], true);
    assert_eq!(control["inputSchema"]["type"], "object");
  }

  #[tokio::test]
  async fn a_client_without_a_handshake_is_served() {
    let server = TestServer::start().await;
    let ask = async |method: &str, params: Value| {
      let mut message = request(1, method, params);
      message["params"]["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": stateless::VERSION,
        "io.modelcontextprotocol/clientCapabilities": {},
      });
      let mut post = server.post("/mcp", &message);
      for (name, value) in stateless::headers_for(&message) {
        post = post.header(name, value);
      }
      let response = post.send().await.expect("send");
      let status = response.status().as_u16();
      (status, response.json::<Value>().await.expect("json"))
    };
    let (status, found) = ask("server/discover", json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(found["result"]["resultType"], "complete");
    assert!(found["result"]["instructions"].is_string());
    let (_, list) = ask("tools/list", json!({})).await;
    assert_eq!(
      list["result"]["tools"].as_array().expect("tools").len(),
      TOOLS.len()
    );
    assert_eq!(list["result"]["cacheScope"], "public");
    let (_, call) = ask("tools/call", json!({ "name": "list_computer_apps" })).await;
    assert_eq!(
      call["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
      "emufleet"
    );
    let (status, missing) = ask("resources/list", json!({})).await;
    assert_eq!(status, 404);
    assert_eq!(missing["error"]["code"], METHOD_NOT_FOUND);
  }

  #[tokio::test]
  async fn protocol_errors_are_json_rpc_errors() {
    let server = TestServer::start().await;
    let (_, _, missing) = rpc(&server, request(1, "resources/list", json!({}))).await;
    assert_eq!(missing["error"]["code"], METHOD_NOT_FOUND);
    assert_eq!(missing["id"], 1);

    let (_, _, unknown) = rpc(
      &server,
      request(
        2,
        "tools/call",
        json!({ "name": "format_disk", "arguments": {} }),
      ),
    )
    .await;
    assert_eq!(unknown["error"]["code"], INVALID_PARAMS);

    let (_, _, nameless) = rpc(&server, request(3, "tools/call", json!({}))).await;
    assert_eq!(nameless["error"]["code"], INVALID_PARAMS);

    let (status, _, wrong_version) = rpc(
      &server,
      json!({ "jsonrpc": "1.0", "id": 4, "method": "ping" }),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(wrong_version["error"]["code"], INVALID_REQUEST);

    let parse = TestServer::client()
      .post(format!("{}/mcp", server.base))
      .bearer_auth(&server.token)
      .body("{not json")
      .send()
      .await
      .expect("send");
    assert_eq!(parse.status(), 400);
    let body: Value = parse.json().await.expect("json");
    assert_eq!(body["error"]["code"], PARSE_ERROR);
    assert!(body["id"].is_null());

    let bad_header = server
      .post("/mcp", &request(5, "ping", Value::Null))
      .header(PROTOCOL_HEADER, "1999-01-01")
      .send()
      .await
      .expect("send");
    assert_eq!(bad_header.status(), 400);
    let bad_header: Value = bad_header.json().await.expect("json");
    assert_eq!(bad_header["error"]["data"]["requested"], "1999-01-01");
  }

  #[tokio::test]
  async fn tool_failures_are_results_with_is_error() {
    let server = TestServer::start().await;
    let (status, _, bad_args) = rpc(
      &server,
      request(
        1,
        "tools/call",
        json!({ "name": "control_computer_app", "arguments": { "app_id": "a1" } }),
      ),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(bad_args["result"]["isError"], true);
    assert!(
      bad_args["result"]["content"][0]["text"]
        .as_str()
        .expect("text")
        .contains("action")
    );

    let (_, _, unavailable) = rpc(
      &server,
      request(2, "tools/call", json!({ "name": "list_routes" })),
    )
    .await;
    assert_eq!(unavailable["result"]["isError"], true);
    assert!(
      unavailable["result"]["content"][0]["text"]
        .as_str()
        .expect("text")
        .contains("damaged")
    );

    let (_, _, missing) = rpc(
      &server,
      request(
        3,
        "tools/call",
        json!({ "name": "open_computer_app", "arguments": { "app_id": "missing" } }),
      ),
    )
    .await;
    assert_eq!(missing["result"]["isError"], true);
  }

  #[tokio::test]
  async fn tool_calls_return_content_and_are_logged_by_name() {
    let server = TestServer::start().await;
    let (_, _, listed) = rpc(
      &server,
      request(
        1,
        "tools/call",
        json!({ "name": "list_computer_apps", "arguments": {} }),
      ),
    )
    .await;
    assert_eq!(listed["result"]["isError"], false);
    let text = listed["result"]["content"][0]["text"]
      .as_str()
      .expect("text");
    let list: Value = serde_json::from_str(text).expect("json text");
    assert_eq!(list["apps"][0]["id"], "a1");

    let (_, _, shot) = rpc(
      &server,
      request(
        2,
        "tools/call",
        json!({ "name": "screenshot_computer_app", "arguments": { "app_id": "a1" } }),
      ),
    )
    .await;
    let image = &shot["result"]["content"][0];
    assert_eq!(image["type"], "image");
    assert_eq!(image["mimeType"], "image/png");
    assert_eq!(image["data"], "iVBORw0KGgo=");

    let tools: Vec<Option<String>> = server.log.recent().into_iter().map(|r| r.tool).collect();
    assert_eq!(
      tools,
      vec![
        Some("list_computer_apps".into()),
        Some("screenshot_computer_app".into())
      ]
    );
  }

  #[tokio::test]
  async fn batches_answer_requests_and_skip_notifications() {
    let server = TestServer::start().await;
    let (status, _, replies) = rpc(
      &server,
      json!([
        request(1, "ping", Value::Null),
        { "jsonrpc": "2.0", "method": "notifications/initialized" },
        request(2, "tools/list", Value::Null),
      ]),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(replies.as_array().expect("array").len(), 2);

    let (status, _, _) = rpc(&server, json!([])).await;
    assert_eq!(status, 400);
  }

  #[tokio::test]
  async fn get_and_delete_are_405() {
    let server = TestServer::start().await;
    let get = server.get("/mcp").send().await.expect("send");
    assert_eq!(get.status(), 405);
    assert_eq!(
      get.headers().get("allow").and_then(|v| v.to_str().ok()),
      Some("POST")
    );
    let delete = TestServer::client()
      .delete(format!("{}/mcp", server.base))
      .bearer_auth(&server.token)
      .send()
      .await
      .expect("send");
    assert_eq!(delete.status(), 405);
  }
}
