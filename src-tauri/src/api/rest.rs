//! REST routes under `/v1`. Each route names a tool from [`super::tools`] and
//! passes its path parameters, query and JSON body as that tool's arguments.

use super::backend::{ApiError, Outcome};
use super::server::{Ctx, error_response, json_response};
use super::tools::{self, Op};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{Uri, Version};
use axum::response::Response;
use serde_json::{Map, Value, json};
use std::sync::Arc;

type Args = Map<String, Value>;

/// An empty body is `{}`. Anything else must be a JSON object.
fn body_args(body: &Bytes) -> Result<Args, ApiError> {
  if body.iter().all(u8::is_ascii_whitespace) {
    return Ok(Args::new());
  }
  match serde_json::from_slice::<Value>(body) {
    Ok(Value::Object(map)) => Ok(map),
    Ok(_) => Err(ApiError::invalid("The request body must be a JSON object.")),
    Err(e) => Err(ApiError::invalid(format!(
      "The request body is not valid JSON: {e}"
    ))),
  }
}

fn query_pairs(uri: &Uri) -> Vec<(String, String)> {
  uri
    .query()
    .map(|q| {
      url::form_urlencoded::parse(q.as_bytes())
        .into_owned()
        .collect()
    })
    .unwrap_or_default()
}

async fn run(ctx: &Ctx, tool: &str, args: Args) -> Result<Outcome, ApiError> {
  let op = tools::parse(tool, Value::Object(args)).map_err(|e| ApiError::invalid(e.to_string()))?;
  ctx.backend.run(op).await
}

fn respond(result: Result<Outcome, ApiError>, inline_image: bool) -> Response {
  match result {
    Ok(Outcome::Json(value)) => json_response(200, &value),
    Ok(Outcome::Image {
      base64,
      mime,
      mut details,
    }) => {
      if inline_image && let Some(fields) = details.as_object_mut() {
        fields.insert("image_base64".into(), Value::String(base64));
        fields.insert("mime_type".into(), Value::String(mime.into()));
      }
      json_response(200, &details)
    }
    Err(error) => error_response(&error),
  }
}

/// A saved image is not sent as text too: its path is enough.
async fn call(ctx: &Ctx, tool: &str, args: Args) -> Response {
  let saving = args.contains_key("save_to_directory");
  respond(run(ctx, tool, args).await, !saving)
}

pub async fn health() -> Response {
  json_response(
    200,
    &json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
  )
}

/// `GET /v1/proof?nonce=<hex>`: proof that this server holds the token, with
/// no token sent. See [`super::auth::proof`].
pub async fn proof(State(ctx): State<Arc<Ctx>>, uri: Uri) -> Response {
  let nonce = query_pairs(&uri)
    .into_iter()
    .find_map(|(key, value)| (key == "nonce").then_some(value))
    .unwrap_or_default();
  if !super::auth::valid_nonce(&nonce) {
    return error_response(&ApiError::invalid(
      "nonce must be 32 to 128 lowercase hex characters.",
    ));
  }
  match ctx.tokens.get() {
    Some(token) => json_response(200, &json!({ "proof": super::auth::proof(&token, &nonce) })),
    None => error_response(&ApiError::unavailable("The local API has no token yet.")),
  }
}

/// `418 I'm a teapot`, animated over HTTP/1.1. Not in the OpenAPI document,
/// and the guard asks for the token here as on every route.
pub async fn teapot(version: Version) -> Response {
  crate::eggs::teapot::response(version >= Version::HTTP_11)
}

/// Turn this server off. The app stays open.
pub async fn api_off(State(ctx): State<Arc<Ctx>>) -> Response {
  respond(ctx.backend.run(Op::ApiOff).await, true)
}

/// Any tool, with the JSON body as its arguments: the same call as MCP
/// `tools/call`.
pub async fn tool(State(ctx): State<Arc<Ctx>>, Path(name): Path<String>, body: Bytes) -> Response {
  match body_args(&body) {
    Ok(args) => call(&ctx, &name, args).await,
    Err(error) => error_response(&error),
  }
}

pub async fn not_found() -> Response {
  error_response(&ApiError::not_found(
    "No such route. GET /v1/openapi.json lists them.",
  ))
}

pub async fn list_apps(State(ctx): State<Arc<Ctx>>) -> Response {
  call(&ctx, "list_computer_apps", Args::new()).await
}

pub async fn list_routes(State(ctx): State<Arc<Ctx>>) -> Response {
  call(&ctx, "list_routes", Args::new()).await
}

pub async fn add_proxy(State(ctx): State<Arc<Ctx>>, body: Bytes) -> Response {
  match body_args(&body) {
    Ok(args) => call(&ctx, "add_proxy", args).await,
    Err(error) => error_response(&error),
  }
}

pub async fn import_routes(State(ctx): State<Arc<Ctx>>, body: Bytes) -> Response {
  match body_args(&body) {
    Ok(args) => call(&ctx, "import_routes", args).await,
    Err(error) => error_response(&error),
  }
}

fn route_only(route_id: String) -> Args {
  let mut args = Args::new();
  args.insert("route_id".into(), Value::String(route_id));
  args
}

pub async fn check_route(State(ctx): State<Arc<Ctx>>, Path(route_id): Path<String>) -> Response {
  call(&ctx, "check_route", route_only(route_id)).await
}

pub async fn delete_route(State(ctx): State<Arc<Ctx>>, Path(route_id): Path<String>) -> Response {
  call(&ctx, "delete_route", route_only(route_id)).await
}

pub async fn openapi(State(ctx): State<Arc<Ctx>>) -> Response {
  json_response(200, &openapi_document(ctx.port))
}

/// A route of the OpenAPI document: method, path, tool, and which of the
/// tool's arguments come from the path.
struct Route {
  method: &'static str,
  path: &'static str,
  tool: &'static str,
  in_path: &'static [&'static str],
}

const ROUTES: &[Route] = &[
  Route {
    method: "get",
    path: "/v1/apps",
    tool: "list_computer_apps",
    in_path: &[],
  },
  Route {
    method: "get",
    path: "/v1/routes",
    tool: "list_routes",
    in_path: &[],
  },
  Route {
    method: "post",
    path: "/v1/routes",
    tool: "add_proxy",
    in_path: &[],
  },
  Route {
    method: "post",
    path: "/v1/routes/import",
    tool: "import_routes",
    in_path: &[],
  },
  Route {
    method: "delete",
    path: "/v1/routes/{route_id}",
    tool: "delete_route",
    in_path: &["route_id"],
  },
  Route {
    method: "post",
    path: "/v1/routes/{route_id}/check",
    tool: "check_route",
    in_path: &["route_id"],
  },
];

/// The answer of a tool. A picture has a schema, because scripts read it.
fn success(tool: &str) -> Value {
  let content = if tool == "screenshot_computer_app" {
    json!({ "schema": {
      "type": "object",
      "properties": {
        "width": { "type": "integer", "description": "Width of the image." },
        "height": { "type": "integer", "description": "Height of the image." },
        "screen_width": { "type": "integer" },
        "screen_height": { "type": "integer" },
        "path": { "type": ["string", "null"], "description": "The saved file, with save_to_directory." },
        "image_base64": { "type": "string" },
        "mime_type": { "type": "string" },
      },
    } })
  } else {
    json!({})
  };
  json!({ "description": "Success.", "content": { "application/json": content } })
}

fn operation(route: &Route) -> Value {
  let Some(tool) = tools::find(route.tool) else {
    return json!({});
  };
  let schema = &tool.input_schema;
  let properties = schema["properties"]
    .as_object()
    .cloned()
    .unwrap_or_default();
  let parameters: Vec<Value> = route
    .in_path
    .iter()
    .map(|arg| {
      json!({
        "name": arg,
        "in": "path",
        "required": true,
        "schema": properties.get(*arg).cloned().unwrap_or(json!({ "type": "string" })),
      })
    })
    .collect();
  let taken = route.in_path;
  let body_props: Map<String, Value> = properties
    .into_iter()
    .filter(|(key, _)| !taken.contains(&key.as_str()))
    .collect();
  let body_required: Vec<Value> = schema["required"]
    .as_array()
    .cloned()
    .unwrap_or_default()
    .into_iter()
    .filter(|key| key.as_str().is_some_and(|k| !taken.contains(&k)))
    .collect();

  let mut op = json!({
    "operationId": tool.name,
    "summary": tool.title,
    "description": tool.description,
    "parameters": parameters,
    "responses": {
      "200": success(tool.name),
      "default": {
        "description": "Error.",
        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } },
      },
    },
  });
  if route.method == "post" && !body_props.is_empty() {
    op["requestBody"] = json!({
      "required": !body_required.is_empty(),
      "content": { "application/json": { "schema": {
        "type": "object",
        "properties": body_props,
        "required": body_required,
        "additionalProperties": false,
      } } },
    });
  }
  op
}

/// The OpenAPI 3.1 description of every route.
pub fn openapi_document(port: u16) -> Value {
  let mut paths = Map::new();
  for route in ROUTES {
    let entry = paths
      .entry(route.path.to_string())
      .or_insert_with(|| json!({}));
    entry[route.method] = operation(route);
  }
  for tool in tools::TOOLS.iter() {
    paths.insert(
      format!("/v1/tools/{}", tool.name),
      json!({ "post": {
        "operationId": format!("tool_{}", tool.name),
        "summary": tool.title,
        "description": tool.description,
        "requestBody": {
          "required": tool.input_schema["required"].as_array().is_some_and(|r| !r.is_empty()),
          "content": { "application/json": { "schema": tool.input_schema } },
        },
        "responses": {
          "200": success(tool.name),
          "default": {
            "description": "Error.",
            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } },
          },
        },
      } }),
    );
  }
  let answer =
    json!({ "200": { "description": "Success.", "content": { "application/json": {} } } });
  paths.insert(
    "/v1/api/off".into(),
    json!({ "post": {
      "operationId": "api_off",
      "summary": "Turn the local API off. The app stays open, and `emufleet api on` turns it on again.",
      "responses": answer,
    } }),
  );
  paths.insert(
    "/v1/health".into(),
    json!({ "get": {
      "operationId": "health",
      "summary": "Health check. Needs no token.",
      "security": [],
      "responses": { "200": { "description": "Server is up.", "content": { "application/json": {} } } },
    } }),
  );
  json!({
    "openapi": "3.1.0",
    "info": {
      "title": "EmuFleet local API",
      "version": env!("CARGO_PKG_VERSION"),
      "description": "Control the Android apps of the running EmuFleet app. Listens on 127.0.0.1 only. The MCP endpoint is POST /mcp.",
    },
    "servers": [{ "url": format!("http://127.0.0.1:{port}") }],
    "security": [{ "bearer": [] }],
    "components": {
      "securitySchemes": { "bearer": { "type": "http", "scheme": "bearer" } },
      "schemas": {
        "Error": {
          "type": "object",
          "properties": { "error": {
            "type": "object",
            "properties": { "kind": { "type": "string" }, "message": { "type": "string" } },
            "required": ["kind", "message"],
          } },
          "required": ["error"],
        },
      },
    },
    "paths": paths,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::api::compat::{AppArgs, CompatOp};
  use crate::api::routes::{RouteArgs, RouteOp};
  use crate::api::server::tests::TestServer;

  const CONTROL: &str = "/v1/tools/control_computer_app";

  #[test]
  fn every_route_names_a_real_tool() {
    for route in ROUTES {
      assert!(tools::find(route.tool).is_some(), "{}", route.tool);
    }
  }

  #[test]
  fn the_openapi_document_lists_every_route_and_tool() {
    let doc = openapi_document(47321);
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["servers"][0]["url"], "http://127.0.0.1:47321");
    for route in ROUTES {
      assert!(
        doc["paths"][route.path][route.method].is_object(),
        "{} {}",
        route.method,
        route.path
      );
    }
    let check = &doc["paths"]["/v1/routes/{route_id}/check"]["post"];
    assert_eq!(check["parameters"][0]["name"], "route_id");
    assert!(check["requestBody"].is_null(), "the id is in the path");
    let body = &doc["paths"][CONTROL]["post"]["requestBody"]["content"]["application/json"];
    assert_eq!(body["schema"]["required"], json!(["app_id", "action"]));
  }

  #[tokio::test]
  async fn the_api_is_turned_off_by_the_backend() {
    let server = TestServer::start().await;
    let off = server
      .post("/v1/api/off", &json!({}))
      .send()
      .await
      .expect("send");
    assert_eq!(off.status(), 200);
    assert_eq!(*server.backend.calls.lock().expect("calls"), [Op::ApiOff]);
  }

  #[tokio::test]
  async fn any_tool_runs_at_its_own_path() {
    let server = TestServer::start().await;
    let open = server
      .post("/v1/tools/open_computer_app", &json!({ "app_id": "a1" }))
      .send()
      .await
      .expect("send");
    assert_eq!(open.status(), 200);
    let apps = server.get("/v1/apps").send().await.expect("send");
    assert_eq!(apps.status(), 200);
    assert_eq!(
      *server.backend.calls.lock().expect("calls"),
      [
        Op::Compat(CompatOp::Open(AppArgs {
          app_id: "a1".into()
        })),
        Op::Compat(CompatOp::List),
      ]
    );
  }

  #[tokio::test]
  async fn route_routes_pass_their_ids_to_the_tools() {
    let server = TestServer::start().await;
    for response in [
      server
        .post("/v1/routes/import", &json!({ "text": "1.2.3.4:8080" }))
        .send()
        .await
        .expect("send"),
      server
        .post("/v1/routes/r1/check", &json!({}))
        .send()
        .await
        .expect("send"),
      TestServer::client()
        .delete(format!("{}/v1/routes/r1", server.base))
        .bearer_auth(&server.token)
        .send()
        .await
        .expect("send"),
    ] {
      assert_eq!(response.status(), 200);
    }
    let calls = server.backend.calls.lock().expect("calls").clone();
    assert!(
      matches!(&calls[0], Op::Routes(RouteOp::Import(a)) if a.text == "1.2.3.4:8080"),
      "{calls:?}"
    );
    let route = RouteArgs {
      route_id: "r1".into(),
    };
    assert_eq!(calls[1], Op::Routes(RouteOp::Check(route.clone())));
    assert_eq!(calls[2], Op::Routes(RouteOp::Delete(route)));
  }

  #[tokio::test]
  async fn bad_input_is_a_400_with_a_json_error() {
    let server = TestServer::start().await;
    for body in ["not json", "[1]", "{}", r#"{"app_id": "a1", "action": ""}"#] {
      let response = TestServer::client()
        .post(format!("{}{CONTROL}", server.base))
        .bearer_auth(&server.token)
        .body(body)
        .send()
        .await
        .expect("send");
      assert_eq!(response.status(), 400, "{body}");
      let error: Value = response.json().await.expect("json");
      assert_eq!(error["error"]["kind"], "invalid_argument");
    }
    assert!(server.backend.calls.lock().expect("calls").is_empty());
  }

  #[tokio::test]
  async fn backend_errors_keep_their_status() {
    let server = TestServer::start().await;
    let missing = server
      .post(
        "/v1/tools/open_computer_app",
        &json!({ "app_id": "missing" }),
      )
      .send()
      .await
      .expect("send");
    assert_eq!(missing.status(), 404);
    let routes = server.get("/v1/routes").send().await.expect("send");
    assert_eq!(routes.status(), 503);
    let body: Value = routes.json().await.expect("json");
    assert_eq!(body["error"]["kind"], "unavailable");
    let nowhere = server.get("/v1/nowhere").send().await.expect("send");
    assert_eq!(nowhere.status(), 404);
  }

  #[tokio::test]
  async fn a_screenshot_is_inline_unless_saved() {
    let server = TestServer::start().await;
    let folder = if cfg!(windows) {
      "C:\\shots"
    } else {
      "/tmp/shots"
    };
    let shot = async |body: Value| -> Value {
      let post = server.post("/v1/tools/screenshot_computer_app", &body);
      let response = post.send().await.expect("send");
      response.json().await.expect("json")
    };
    let inline = shot(json!({ "app_id": "a1" })).await;
    assert_eq!(inline["image_base64"], "iVBORw0KGgo=");
    assert_eq!(inline["mime_type"], "image/png");
    let saved = shot(json!({ "app_id": "a1", "save_to_directory": folder })).await;
    assert!(saved["image_base64"].is_null());
    assert_eq!(saved["width"], 1);
  }
}
