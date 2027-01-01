//! The network of an app: a route of the library, through a gateway of its
//! own on 127.0.0.1. It fails closed.

use super::engine::Engine;
use super::library::Found;
use super::model::{Failure, FailureKind, Network};
use crate::egress;

/// Names the gateway of one start of an app.
pub fn gateway(id: &str, attempt: u64) -> String {
  format!("app-{id}-{attempt}")
}

fn missing() -> Failure {
  Failure::new(
    FailureKind::RouteMissing,
    "The proxy or VPN of this app is not there any more. Choose another one.",
  )
}

/// Check that the network of the options is there.
pub fn check(network: &Network) -> Result<(), Failure> {
  match network {
    Network::Route { route_id } => {
      let known = egress::library().read(|library| library.find(route_id).is_some());
      known.then_some(()).ok_or_else(missing)
    }
    Network::Computer | Network::Off => Ok(()),
  }
}

/// The proxy that BareAPK gets for an app. `None` when it has no route.
pub async fn connect(gateway: &str, network: &Network) -> Result<Option<String>, Failure> {
  let Network::Route { route_id } = network else {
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
        "The proxy or VPN of this app could not start.",
      )
      .detail(error.to_string())
    })?;
  Ok(Some(proxy))
}

/// Close the gateway of an app that has ended or has no route any more.
pub fn disconnect(gateway: &str) {
  egress::runtime().detach(gateway);
}

impl Engine {
  /// The names of the apps that go through this route.
  pub fn names_on_route(&self, route: &str) -> Vec<String> {
    let is_on = |found: &Found| matches!(&found.entry.options.network, Network::Route { route_id } if route_id == route);
    let all = self.library.list().into_iter().filter(is_on);
    all.map(|found| found.name().to_string()).collect()
  }
}
