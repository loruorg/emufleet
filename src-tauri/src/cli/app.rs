//! `emufleet api`, and the way every other command reaches the running app.

use super::{Args, Failure, print, print_json, usage};
use crate::api::bridge::{Endpoint, Session, Trust};
use crate::api::{auth, standby, validate_port};
use crate::config::ConfigStore;
use serde_json::{Value, json};
use std::time::Duration;

/// How long a call may take. An action that waits in an app can name its own
/// limit.
const CALL_TIMEOUT: Duration = Duration::from_secs(660);

/// A way to the running app that has proved that it holds the token.
pub struct App {
  client: reqwest::Client,
  base: String,
  token: String,
}

/// What a request to the app gave.
pub struct Answer {
  pub ok: bool,
  pub body: Value,
}

impl Answer {
  /// The body, or the error sentence of the API.
  pub fn into_result(self) -> Result<Value, String> {
    if self.ok {
      return Ok(self.body);
    }
    Err(
      self.body["error"]["message"]
        .as_str()
        .unwrap_or("EmuFleet refused the request.")
        .to_string(),
    )
  }
}

fn client() -> Result<reqwest::Client, String> {
  reqwest::Client::builder()
    .no_proxy()
    .build()
    .map_err(|e| format!("Could not build an HTTP client: {e}"))
}

/// The app when its API answers, and `None` when nothing listens.
pub async fn running() -> Result<Option<App>, String> {
  let endpoint = Endpoint::locate();
  let Some(token) = auth::read_token(&endpoint.token_file) else {
    return Ok(None);
  };
  let client = client()?;
  match Session::default().trust(&client, &endpoint, &token).await {
    Trust::Proven => Ok(Some(App {
      client,
      base: endpoint.base,
      token,
    })),
    Trust::NoServer => Ok(None),
    Trust::Unproven => Err(format!(
      "Another program answers on {}. Choose another port: emufleet api on --port <n>",
      endpoint.base
    )),
  }
}

/// The app, started when it is closed. The API must be on already.
pub async fn connect() -> Result<App, String> {
  if let Some(app) = running().await? {
    return Ok(app);
  }
  if !ConfigStore::load().get().api.enabled {
    return Err("The local API is off. Turn it on: emufleet api on".to_string());
  }
  turn_on(None).await
}

/// Turn the API on in the running app, or start the app with it on.
pub async fn turn_on(port: Option<u16>) -> Result<App, String> {
  let mut arguments = vec![crate::api::ARG_ON.to_string()];
  arguments.extend(port.map(|port| format!("{}={port}", crate::api::ARG_PORT)));
  let base = port.map_or_else(
    || Endpoint::locate().base,
    |port| format!("http://127.0.0.1:{port}"),
  );
  let client = client()?;
  if !standby::start_app_with(&client, &format!("{base}/v1/health"), &arguments).await {
    return Err(format!(
      "EmuFleet did not answer on {base}. Open the app: Connect shows why the API did not start."
    ));
  }
  running()
    .await?
    .ok_or_else(|| format!("EmuFleet stopped answering on {base}."))
}

impl App {
  pub fn base(&self) -> &str {
    &self.base
  }

  async fn send(&self, request: reqwest::RequestBuilder) -> Result<Answer, String> {
    let response = request
      .bearer_auth(&self.token)
      .timeout(CALL_TIMEOUT)
      .send()
      .await
      .map_err(|e| format!("EmuFleet did not answer: {e}"))?;
    let ok = response.status().is_success();
    let body = response
      .json()
      .await
      .map_err(|e| format!("EmuFleet's answer was no JSON: {e}"))?;
    Ok(Answer { ok, body })
  }

  pub async fn get(&self, path: &str) -> Result<Answer, String> {
    self
      .send(self.client.get(format!("{}{path}", self.base)))
      .await
  }

  pub async fn post(&self, path: &str, body: &Value) -> Result<Answer, String> {
    let request = self.client.post(format!("{}{path}", self.base)).json(body);
    self.send(request).await
  }
}

/// What `api status` says.
fn status_json(app: Option<&App>) -> Value {
  let endpoint = Endpoint::locate();
  let base = app.map_or(endpoint.base.as_str(), App::base);
  json!({
    "enabled": ConfigStore::load().get().api.enabled,
    "running": app.is_some(),
    "url": base,
    "mcp_url": format!("{base}/mcp"),
    "token_file": endpoint.token_file,
  })
}

fn show(status: &Value, as_json: bool) {
  if as_json {
    return print_json(status);
  }
  let state = match (&status["running"], &status["enabled"]) {
    (Value::Bool(true), _) => "The local API is on.",
    (_, Value::Bool(true)) => "The local API is on, and the app is closed.",
    _ => "The local API is off. Turn it on: emufleet api on",
  };
  print(&format!(
    "{state}\nHTTP: {}\nMCP: {}\nToken file: {}\n",
    status["url"].as_str().unwrap_or_default(),
    status["mcp_url"].as_str().unwrap_or_default(),
    status["token_file"].as_str().unwrap_or_default(),
  ));
}

pub async fn run(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  let port = args
    .value("--port")?
    .map(|port| {
      port
        .parse::<u16>()
        .map_err(|_| "--port needs a number from 1024 to 65535.".to_string())
        .and_then(validate_port)
        .map_err(usage)
    })
    .transpose()?;
  let action = args.next();
  args.done()?;
  match action.as_deref() {
    Some("on") => {
      let app = match running().await? {
        Some(app) if port.is_none_or(|port| app.base().ends_with(&format!(":{port}"))) => app,
        _ => turn_on(port).await?,
      };
      show(&status_json(Some(&app)), as_json);
    }
    Some("off") => {
      match running().await? {
        Some(app) => {
          app.post("/v1/api/off", &json!({})).await?.into_result()?;
          wait_until_off().await?;
        }
        None => ConfigStore::load().update(|config| config.api.enabled = false),
      }
      show(&status_json(None), as_json);
    }
    Some("status") | None => show(&status_json(running().await?.as_ref()), as_json),
    Some(other) => return Err(usage(format!("Unknown command: api {other}."))),
  }
  Ok(())
}

async fn wait_until_off() -> Result<(), String> {
  for _ in 0..40 {
    if running().await?.is_none() {
      return Ok(());
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
  }
  Err("The local API still answers. Turn it off in Connect.".to_string())
}
