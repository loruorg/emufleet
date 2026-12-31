//! The network of an app: a route of the library, through a gateway of its
//! own on 127.0.0.1. It fails closed, as the gateway of a device does.

use super::model::{Failure, FailureKind, Network};
use crate::egress;
use crate::egress::model::RouteCoverage;

/// Names the gateway of one start of an app beside those of the devices.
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
  let attached = egress::runtime()
    .attach(
      gateway,
      &[gateway.to_string()],
      route_id,
      &upstream,
      Some(RouteCoverage::TCP_ONLY),
      &crate::paths::config_dir(),
    )
    .await
    .map_err(|error| {
      Failure::new(
        FailureKind::RouteMissing,
        "The proxy or VPN of this app could not start.",
      )
      .detail(error.to_string())
    })?;
  Ok(Some(attached.proxy.render()))
}

/// Close the gateway of an app that has ended or has no route any more.
pub fn disconnect(gateway: &str) {
  egress::runtime().detach(gateway);
}
