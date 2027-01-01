//! The real [`Backend`]: each operation calls what the interface calls.

use super::backend::{ApiError, Backend, Outcome};
use super::tools::Op;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::json;
use tauri::AppHandle;

pub struct AppBackend {
  app: AppHandle,
}

impl AppBackend {
  pub fn new(app: AppHandle) -> Self {
    Self { app }
  }
}

impl Backend for AppBackend {
  fn run(&self, op: Op) -> BoxFuture<'_, Result<Outcome, ApiError>> {
    Box::pin(async move {
      match op {
        Op::Compat(op) => super::compat::run(op).await,
        Op::Phones(op) => super::phones::run(op).await,
        Op::Routes(op) => super::routes::run(op).await,
        Op::ApiOff => {
          super::turn_off(&self.app);
          to_json(json!({ "enabled": false }))
        }
      }
    })
  }
}

pub(super) fn to_json<T: Serialize>(value: T) -> Result<Outcome, ApiError> {
  serde_json::to_value(value)
    .map(Outcome::Json)
    .map_err(|e| ApiError::failed(format!("Could not encode the reply: {e}")))
}
