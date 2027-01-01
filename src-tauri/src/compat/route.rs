//! The way of a phone to the internet: a route of the library, through a
//! gateway on 127.0.0.1 for each of its open apps. It fails closed.

use super::model::{Failure, FailureKind};
use crate::egress;
use crate::phones::model::Route;
use crate::phones::store::Exit;

/// Names the gateway of one start of an app.
pub fn gateway(id: &str, attempt: u64) -> String {
  format!("app-{id}-{attempt}")
}

fn missing() -> Failure {
  Failure::new(
    FailureKind::RouteMissing,
    "The proxy or VPN of this phone is not there any more. Choose another one.",
  )
}

/// Check that a route is there.
pub fn check(route: &Route) -> Result<(), Failure> {
  match route {
    Route::Route { route_id } => {
      let known = egress::library().read(|library| library.find(route_id).is_some());
      known.then_some(()).ok_or_else(missing)
    }
    Route::Computer => Ok(()),
  }
}

/// The proxy that BareAPK gets for an app. `None` when its phone has no route.
pub async fn connect(gateway: &str, route: &Route) -> Result<Option<String>, Failure> {
  let Route::Route { route_id } = route else {
    return Ok(None);
  };
  let upstream = egress::library()
    .read(|library| library.find(route_id).map(|route| route.upstream()))
    .ok_or_else(missing)?;
  let proxy = egress::runtime()
    .attach(gateway, route_id, &upstream, &crate::paths::config_dir())
    .await
    .map_err(|error| {
      Failure::new(
        FailureKind::RouteMissing,
        "The proxy or VPN of this phone could not start.",
      )
      .detail(error.to_string())
    })?;
  Ok(Some(proxy))
}

/// Close the gateway of an app that has ended or has no route any more.
pub fn disconnect(gateway: &str) {
  egress::runtime().detach(gateway);
}

/// Where the traffic of a phone leaves.
pub async fn exit(route: &Route) -> Result<Exit, Failure> {
  let id = match route {
    Route::Route { route_id } => Some(route_id.as_str()),
    Route::Computer => None,
  };
  let exit = egress::service::locate(id).await;
  exit.map_err(|message| Failure::new(FailureKind::RouteMissing, message))
}
