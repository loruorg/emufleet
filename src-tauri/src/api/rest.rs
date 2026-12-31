//! REST routes under `/v1`. Each route names a tool from [`super::tools`] and
//! passes its path parameters, query and JSON body as that tool's arguments.

use super::backend::{ApiError, Outcome};
use super::server::{Ctx, error_response, json_response};
use super::tools::{self, Op, SetupArgs};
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

/// Body arguments plus the device id from the path.
async fn device_call(ctx: &Ctx, tool: &str, id: String, body: &Bytes) -> Response {
  match body_args(body) {
    Ok(mut args) => {
      args.insert("device_id".into(), Value::String(id));
      call(ctx, tool, args).await
    }
    Err(error) => error_response(&error),
  }
}

fn device_only(id: String) -> Args {
  let mut args = Args::new();
  args.insert("device_id".into(), Value::String(id));
  args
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

/// What setup still needs, and how far a running setup is.
pub async fn setup_state(State(ctx): State<Arc<Ctx>>) -> Response {
  respond(ctx.backend.run(Op::SetupState).await, true)
}

/// Turn this server off. The app stays open.
pub async fn api_off(State(ctx): State<Arc<Ctx>>) -> Response {
  respond(ctx.backend.run(Op::ApiOff).await, true)
}

/// Start setup and answer at once.
pub async fn start_setup(State(ctx): State<Arc<Ctx>>, body: Bytes) -> Response {
  let op = body_args(&body).and_then(|args| {
    tools::args::<SetupArgs>("setup", Value::Object(args))
      .map_err(|e| ApiError::invalid(e.to_string()))
  });
  match op {
    Ok(args) => respond(ctx.backend.run(Op::StartSetup(args)).await, true),
    Err(error) => error_response(&error),
  }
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

pub async fn list_devices(State(ctx): State<Arc<Ctx>>) -> Response {
  call(&ctx, "list_devices", Args::new()).await
}

pub async fn create_device(State(ctx): State<Arc<Ctx>>, body: Bytes) -> Response {
  match body_args(&body) {
    Ok(args) => call(&ctx, "create_device", args).await,
    Err(error) => error_response(&error),
  }
}

pub async fn get_device(State(ctx): State<Arc<Ctx>>, Path(id): Path<String>) -> Response {
  call(&ctx, "get_device", device_only(id)).await
}

pub async fn delete_device(State(ctx): State<Arc<Ctx>>, Path(id): Path<String>) -> Response {
  call(&ctx, "delete_device", device_only(id)).await
}

pub async fn start_device(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "start_device", id, &body).await
}

pub async fn stop_device(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "stop_device", id, &body).await
}

/// The image is returned as `image_base64` with its `mime_type` unless the
/// caller asked for it to be saved, in which case the reply carries the
/// `path` instead.
pub async fn screenshot(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "screenshot", id, &body).await
}

pub async fn shell(State(ctx): State<Arc<Ctx>>, Path(id): Path<String>, body: Bytes) -> Response {
  device_call(&ctx, "shell", id, &body).await
}

pub async fn install_apk(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "install_apk", id, &body).await
}

pub async fn set_location(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "set_location", id, &body).await
}

pub async fn list_snapshots(State(ctx): State<Arc<Ctx>>, Path(id): Path<String>) -> Response {
  call(&ctx, "list_snapshots", device_only(id)).await
}

pub async fn save_snapshot(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "save_snapshot", id, &body).await
}

pub async fn load_snapshot(
  State(ctx): State<Arc<Ctx>>,
  Path((id, name)): Path<(String, String)>,
) -> Response {
  let mut args = device_only(id);
  args.insert("name".into(), Value::String(name));
  call(&ctx, "load_snapshot", args).await
}

pub async fn logcat(State(ctx): State<Arc<Ctx>>, Path(id): Path<String>, uri: Uri) -> Response {
  let mut args = device_only(id);
  for (key, value) in query_pairs(&uri) {
    if key == "lines" {
      match value.parse::<u32>() {
        Ok(lines) => {
          args.insert("lines".into(), json!(lines));
        }
        Err(_) => {
          return error_response(&ApiError::invalid("lines must be a whole number."));
        }
      }
    }
  }
  call(&ctx, "logcat_tail", args).await
}

pub async fn list_images(State(ctx): State<Arc<Ctx>>) -> Response {
  call(&ctx, "list_images", Args::new()).await
}

/// `?q=pixel` keeps only matching profiles.
pub async fn catalog(State(ctx): State<Arc<Ctx>>, uri: Uri) -> Response {
  let mut args = Args::new();
  if let Some((_, q)) = query_pairs(&uri).into_iter().find(|(k, _)| k == "q") {
    args.insert("query".into(), Value::String(q));
  }
  call(&ctx, "list_device_profiles", args).await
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

/// `{"route_id": null}` sends the device direct.
pub async fn assign_route(
  State(ctx): State<Arc<Ctx>>,
  Path(id): Path<String>,
  body: Bytes,
) -> Response {
  device_call(&ctx, "assign_route", id, &body).await
}

pub async fn openapi(State(ctx): State<Arc<Ctx>>) -> Response {
  json_response(200, &openapi_document(ctx.port))
}

/// A route of the OpenAPI document: method, path, tool, and which of the
/// tool's arguments come from the path or the query.
struct Route {
  method: &'static str,
  path: &'static str,
  tool: &'static str,
  in_path: &'static [&'static str],
  in_query: &'static [(&'static str, &'static str)],
}

const ROUTES: &[Route] = &[
  Route {
    method: "get",
    path: "/v1/devices",
    tool: "list_devices",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices",
    tool: "create_device",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "get",
    path: "/v1/devices/{id}",
    tool: "get_device",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "delete",
    path: "/v1/devices/{id}",
    tool: "delete_device",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/start",
    tool: "start_device",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/stop",
    tool: "stop_device",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/screenshot",
    tool: "screenshot",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/shell",
    tool: "shell",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/install",
    tool: "install_apk",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/location",
    tool: "set_location",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "get",
    path: "/v1/devices/{id}/snapshots",
    tool: "list_snapshots",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/snapshots",
    tool: "save_snapshot",
    in_path: &["device_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/snapshots/{name}/load",
    tool: "load_snapshot",
    in_path: &["device_id", "name"],
    in_query: &[],
  },
  Route {
    method: "get",
    path: "/v1/devices/{id}/logcat",
    tool: "logcat_tail",
    in_path: &["device_id"],
    in_query: &[("lines", "lines")],
  },
  Route {
    method: "get",
    path: "/v1/images",
    tool: "list_images",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "get",
    path: "/v1/catalog",
    tool: "list_device_profiles",
    in_path: &[],
    in_query: &[("q", "query")],
  },
  Route {
    method: "get",
    path: "/v1/routes",
    tool: "list_routes",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/routes",
    tool: "add_proxy",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/routes/import",
    tool: "import_routes",
    in_path: &[],
    in_query: &[],
  },
  Route {
    method: "delete",
    path: "/v1/routes/{route_id}",
    tool: "delete_route",
    in_path: &["route_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/routes/{route_id}/check",
    tool: "check_route",
    in_path: &["route_id"],
    in_query: &[],
  },
  Route {
    method: "post",
    path: "/v1/devices/{id}/route",
    tool: "assign_route",
    in_path: &["device_id"],
    in_query: &[],
  },
];

fn path_name(arg: &str) -> &str {
  if arg == "device_id" { "id" } else { arg }
}

/// The fields of a device record that a script needs.
fn device_schema() -> Value {
  json!({
    "type": "object",
    "properties": {
      "id": { "type": "string" },
      "display_name": { "type": "string" },
      "status": {
        "type": "string",
        "enum": ["stopped", "booting", "running", "stopping", "not_responding", "error"],
        "description": "not_responding: the emulator runs, but the boot takes longer than expected. It becomes running when the boot is complete.",
      },
      "error_message": { "type": ["string", "null"], "description": "Why the status is error or not_responding." },
      "api_level": { "type": "integer" },
      "abi": { "type": "string" },
      "tag": { "type": "string", "description": "The kind of system image, such as google_apis_playstore." },
      "port": { "type": "integer", "description": "Console port, or 0 when the device is not running." },
      "created_at": { "type": "string" },
    },
    "required": ["id", "display_name", "status", "api_level", "port"],
  })
}

/// The answer of a tool. The tools that scripts read first have a schema.
fn success(tool: &str) -> Value {
  let device = json!({ "$ref": "#/components/schemas/Device" });
  let schema = match tool {
    "list_devices" => Some(json!({ "type": "array", "items": device })),
    "get_device" | "create_device" | "start_device" | "stop_device" | "restart_device"
    | "wait_for_boot" => Some(device),
    "screenshot" | "screenshot_computer_app" => Some(json!({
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
    })),
    "shell" => Some(json!({
      "type": "object",
      "properties": {
        "exit_code": { "type": ["integer", "null"] },
        "stdout": { "type": "string" },
        "stderr": { "type": "string" },
        "truncated": { "type": "boolean" },
      },
    })),
    _ => None,
  };
  let content = schema.map_or(json!({}), |schema| json!({ "schema": schema }));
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
  let mut parameters: Vec<Value> = route
    .in_path
    .iter()
    .map(|arg| {
      json!({
        "name": path_name(arg),
        "in": "path",
        "required": true,
        "schema": properties.get(*arg).cloned().unwrap_or(json!({ "type": "string" })),
      })
    })
    .collect();
  parameters.extend(route.in_query.iter().map(|(name, arg)| {
    json!({
      "name": name,
      "in": "query",
      "required": false,
      "schema": properties.get(*arg).cloned().unwrap_or(json!({ "type": "string" })),
    })
  }));

  let taken: Vec<&str> = route
    .in_path
    .iter()
    .chain(route.in_query.iter().map(|(_, arg)| arg))
    .copied()
    .collect();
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
    "/v1/setup".into(),
    json!({
      "get": {
        "operationId": "setup_state",
        "summary": "What setup still needs, and how far a running setup is.",
        "responses": answer.clone(),
      },
      "post": {
        "operationId": "start_setup",
        "summary": "Install the emulator and a system image and make a first device. Returns at once.",
        "requestBody": { "required": false, "content": { "application/json": { "schema": {
          "type": "object",
          "properties": {
            "accept_licenses": { "type": "boolean", "description": "The user accepts Google's Android SDK license." },
            "image": { "type": "string", "description": "SDK package id of a system image. The newest stable one when there is none." },
          },
          "additionalProperties": false,
        } } } },
        "responses": answer.clone(),
      },
    }),
  );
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
      "description": "Control the Android emulators of the running EmuFleet app. Listens on 127.0.0.1 only. The MCP endpoint is POST /mcp.",
    },
    "servers": [{ "url": format!("http://127.0.0.1:{port}") }],
    "security": [{ "bearer": [] }],
    "components": {
      "securitySchemes": { "bearer": { "type": "http", "scheme": "bearer" } },
      "schemas": {
        "Device": device_schema(),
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
  use crate::api::server::tests::TestServer;

  #[test]
  fn the_device_schema_has_the_fields_and_states_of_a_record() {
    use crate::device::{Device, DeviceStatus};
    let schema = device_schema();
    let record = serde_json::to_value(Device::default()).expect("record");
    for field in schema["properties"].as_object().expect("fields").keys() {
      assert!(record.get(field).is_some(), "{field}");
    }
    let states = [
      DeviceStatus::Stopped,
      DeviceStatus::Booting,
      DeviceStatus::Running,
      DeviceStatus::Stopping,
      DeviceStatus::NotResponding,
      DeviceStatus::Error,
    ];
    assert_eq!(
      schema["properties"]["status"]["enum"],
      serde_json::to_value(states).expect("states")
    );
  }

  #[test]
  fn every_route_names_a_real_tool() {
    for route in ROUTES {
      assert!(tools::find(route.tool).is_some(), "{}", route.tool);
    }
  }

  #[test]
  fn the_openapi_document_lists_every_route() {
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
    let shell = &doc["paths"]["/v1/devices/{id}/shell"]["post"];
    assert_eq!(shell["parameters"][0]["name"], "id");
    let body = &shell["requestBody"]["content"]["application/json"]["schema"];
    assert!(body["properties"]["command"].is_object());
    assert!(
      body["properties"]["device_id"].is_null(),
      "the id is in the path"
    );
    assert_eq!(body["required"], json!(["command"]));
  }

  #[tokio::test]
  async fn setup_is_read_and_started_by_the_backend() {
    let server = TestServer::start().await;
    let state = server.get("/v1/setup").send().await.expect("send");
    assert_eq!(state.status(), 200);
    let started = server
      .post("/v1/setup", &json!({ "accept_licenses": true }))
      .send()
      .await
      .expect("send");
    assert_eq!(started.status(), 200);
    let wrong = server
      .post("/v1/setup", &json!({ "accept_licences": true }))
      .send()
      .await
      .expect("send");
    assert_eq!(wrong.status(), 400);
    assert_eq!(
      *server.backend.calls.lock().expect("calls"),
      [
        Op::SetupState,
        Op::StartSetup(SetupArgs {
          accept_licenses: true,
          image: None,
        }),
      ]
    );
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
    let tap = server
      .post(
        "/v1/tools/tap",
        &json!({ "device_id": "d1", "x": 0.5, "y": 0.25 }),
      )
      .send()
      .await
      .expect("send");
    assert_eq!(tap.status(), 200);
    let bad = server
      .post(
        "/v1/tools/tap",
        &json!({ "device_id": "d1", "x": 5, "y": 0.25 }),
      )
      .send()
      .await
      .expect("send");
    assert_eq!(bad.status(), 400);
    let calls = server.backend.calls.lock().expect("calls").clone();
    assert!(matches!(calls.as_slice(), [Op::Input(_)]), "{calls:?}");
    let doc = openapi_document(47321);
    assert!(doc["paths"]["/v1/tools/wait_for_boot"]["post"].is_object());
  }

  #[tokio::test]
  async fn routes_pass_path_and_body_to_the_tool() {
    let server = TestServer::start().await;
    let shell = server
      .post(
        "/v1/devices/d1/shell",
        &json!({ "command": "getprop", "timeout_seconds": 5 }),
      )
      .send()
      .await
      .expect("send");
    assert_eq!(shell.status(), 200);
    let start = server
      .post("/v1/devices/d1/start", &json!({}))
      .send()
      .await
      .expect("send");
    assert_eq!(start.status(), 200);
    let load = server
      .post("/v1/devices/d1/snapshots/clean%20boot/load", &json!({}))
      .send()
      .await
      .expect("send");
    assert_eq!(load.status(), 200);
    let logcat = server
      .get("/v1/devices/d1/logcat?lines=50")
      .send()
      .await
      .expect("send");
    assert_eq!(logcat.status(), 200);

    let calls = server.backend.calls.lock().expect("calls").clone();
    assert_eq!(
      calls,
      vec![
        Op::Shell(tools::ShellArgs {
          device_id: "d1".into(),
          command: "getprop".into(),
          timeout_seconds: Some(5),
        }),
        Op::StartDevice(tools::StartArgs {
          device_id: "d1".into(),
          headless: false,
        }),
        Op::LoadSnapshot(tools::SnapshotArgs {
          device_id: "d1".into(),
          name: "clean boot".into(),
        }),
        Op::LogcatTail(tools::LogcatArgs {
          device_id: "d1".into(),
          lines: Some(50),
        }),
      ]
    );
  }

  #[tokio::test]
  async fn route_routes_pass_their_ids_to_the_tools() {
    let server = TestServer::start().await;
    for response in [
      server.get("/v1/routes").send().await.expect("send"),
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
      server
        .post("/v1/devices/d1/route", &json!({ "route_id": null }))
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
    assert_eq!(calls[0], Op::ListRoutes);
    assert!(matches!(&calls[1], Op::ImportRoutes(a) if a.text == "1.2.3.4:8080"));
    assert_eq!(
      calls[2],
      Op::CheckRoute(tools::RouteArgs {
        route_id: "r1".into()
      })
    );
    assert_eq!(
      calls[3],
      Op::AssignRoute(tools::AssignArgs {
        device_id: "d1".into(),
        route_id: None,
      })
    );
    assert_eq!(
      calls[4],
      Op::DeleteRoute(tools::RouteArgs {
        route_id: "r1".into()
      })
    );
    let doc = openapi_document(1);
    assert!(doc["paths"]["/v1/routes/{route_id}"]["delete"].is_object());
    assert_eq!(
      doc["paths"]["/v1/routes/{route_id}/check"]["post"]["parameters"][0]["name"],
      "route_id"
    );
  }

  #[tokio::test]
  async fn bad_input_is_a_400_with_a_json_error() {
    let server = TestServer::start().await;
    for (path, body) in [
      ("/v1/devices/d1/shell", "not json"),
      ("/v1/devices/d1/shell", "[1]"),
      ("/v1/devices/d1/shell", "{}"),
      (
        "/v1/devices/d1/location",
        r#"{"latitude": 99, "longitude": 0}"#,
      ),
    ] {
      let response = TestServer::client()
        .post(format!("{}{path}", server.base))
        .bearer_auth(&server.token)
        .body(body)
        .send()
        .await
        .expect("send");
      assert_eq!(response.status(), 400, "{path} {body}");
      let error: Value = response.json().await.expect("json");
      assert_eq!(error["error"]["kind"], "invalid_argument");
    }
    let lines = server
      .get("/v1/devices/d1/logcat?lines=lots")
      .send()
      .await
      .expect("send");
    assert_eq!(lines.status(), 400);
    assert!(server.backend.calls.lock().expect("calls").is_empty());
  }

  #[tokio::test]
  async fn backend_errors_keep_their_status() {
    let server = TestServer::start().await;
    let missing = server
      .get("/v1/devices/missing")
      .send()
      .await
      .expect("send");
    assert_eq!(missing.status(), 404);
    let images = server.get("/v1/images").send().await.expect("send");
    assert_eq!(images.status(), 503);
    let body: Value = images.json().await.expect("json");
    assert_eq!(body["error"]["kind"], "unavailable");
    let nowhere = server.get("/v1/nowhere").send().await.expect("send");
    assert_eq!(nowhere.status(), 404);
  }

  #[tokio::test]
  async fn a_screenshot_is_inline_unless_saved() {
    let server = TestServer::start().await;
    let inline: Value = server
      .post("/v1/devices/d1/screenshot", &json!({}))
      .send()
      .await
      .expect("send")
      .json()
      .await
      .expect("json");
    assert_eq!(inline["image_base64"], "iVBORw0KGgo=");
    assert_eq!(inline["mime_type"], "image/png");
    let folder = if cfg!(windows) {
      "C:\\shots"
    } else {
      "/tmp/shots"
    };
    for (path, body) in [
      (
        "/v1/devices/d1/screenshot",
        json!({ "save_to_directory": folder }),
      ),
      (
        "/v1/tools/screenshot",
        json!({ "device_id": "d1", "save_to_directory": folder }),
      ),
    ] {
      let saved: Value = server
        .post(path, &body)
        .send()
        .await
        .expect("send")
        .json()
        .await
        .expect("json");
      assert!(saved["image_base64"].is_null(), "{path}");
      assert_eq!(saved["width"], 1, "{path}");
    }
  }
}
