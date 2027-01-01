//! Where the traffic of a route leaves: country, time zone and the area of
//! the address.
//!
//! `GET https://get.geojs.io/v1/ip/geo.json`, a free public service, answers
//! for the address that the request came from. It is asked only when a phone
//! follows its route.

use super::https;
use super::upstream::{BoxStream, DialFuture, Dialer, Target};
use crate::phones::store::Exit;
use serde::Deserialize;
use std::time::Duration;

const HOST: &str = "get.geojs.io";
const PATH: &str = "/v1/ip/geo.json";
const BUDGET: Duration = Duration::from_secs(20);

/// The connection of this computer, without a route.
pub struct Direct;

impl Dialer for Direct {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(async move {
      let (host, port) = match target {
        Target::Ip(address) => (address.ip().to_string(), address.port()),
        Target::Domain(host, port) => (host.clone(), *port),
      };
      let stream = super::dial::connect_server(&host, port).await?;
      Ok(Box::new(stream) as BoxStream)
    })
  }
}

pub async fn run(dialer: &dyn Dialer) -> Result<Exit, String> {
  let answer = tokio::time::timeout(BUDGET, https::get(dialer, HOST, PATH))
    .await
    .map_err(|_| {
      format!(
        "The route did not answer within {} seconds.",
        BUDGET.as_secs()
      )
    })??;
  parse(&answer).ok_or_else(|| "The country of this route is not known.".to_string())
}

fn parse(answer: &str) -> Option<Exit> {
  #[derive(Deserialize)]
  struct Geo {
    country_code: String,
    timezone: Option<String>,
    latitude: Option<String>,
    longitude: Option<String>,
  }
  // The body can come in parts with their sizes around it.
  let body = answer.get(answer.find('{')?..=answer.rfind('}')?)?;
  let geo: Geo = serde_json::from_str(body).ok()?;
  let degrees = |text: Option<String>, limit: f64| {
    let degrees: f64 = text?.parse().ok()?;
    (degrees.abs() <= limit).then_some(degrees)
  };
  Some(Exit {
    country: geo.country_code,
    time_zone: geo.timezone,
    latitude: degrees(geo.latitude, 90.0),
    longitude: degrees(geo.longitude, 180.0),
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_answer_gives_country_zone_and_place() {
    let body = r#"{"country_code":"AL","timezone":"Europe\/Tirane","latitude":"41.3253","longitude":"19.8184","ip":"203.0.113.9"}"#;
    let whole = format!("HTTP/1.1 200 OK\r\n\r\n{body}\n");
    let parts = format!("HTTP/1.1 200 OK\r\n\r\n7f\r\n{body}\r\n0\r\n\r\n");
    for answer in [whole, parts] {
      let exit = parse(&answer).expect("exit");
      assert_eq!(exit.country, "AL");
      assert_eq!(exit.time_zone.as_deref(), Some("Europe/Tirane"));
      assert_eq!(
        (exit.latitude, exit.longitude),
        (Some(41.3253), Some(19.8184))
      );
    }
    let bare = parse(r#"{"country_code":"DE","latitude":"nil"}"#).expect("exit");
    assert_eq!((bare.time_zone, bare.latitude), (None, None));
    assert_eq!(parse("HTTP/1.1 200 OK\r\n\r\nnot json"), None);
  }
}
