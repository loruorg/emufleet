//! A route check: one HTTPS request through the route.
//!
//! `GET https://www.cloudflare.com/cdn-cgi/trace` answers with the address
//! that the request came from (`ip=`) and its country (`loc=`). The time for
//! the whole request is the latency.

use super::https;
use super::model::RouteCheck;
use super::upstream::Dialer;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// The longest time for a check.
pub const BUDGET: Duration = Duration::from_secs(15);
const TRACE_HOST: &str = "www.cloudflare.com";
const TRACE_PATH: &str = "/cdn-cgi/trace";

/// Check a route through its dialer. Never fails: a failure is a check with
/// `ok: false` and a sentence.
pub async fn run(dialer: &dyn Dialer) -> RouteCheck {
  let started = chrono::Utc::now().to_rfc3339();
  match tokio::time::timeout(BUDGET, trace(dialer)).await {
    Err(_) => RouteCheck {
      at: started,
      ok: false,
      exit_ip: None,
      country: None,
      latency_ms: None,
      error: Some(format!(
        "The route did not answer within {} seconds.",
        BUDGET.as_secs()
      )),
    },
    Ok(trace) => {
      let (exit_ip, country, latency_ms, error) = match trace {
        Ok(found) => (found.ip, found.country, Some(found.latency_ms), None),
        Err(error) => (None, None, None, Some(error)),
      };
      RouteCheck {
        at: started,
        ok: error.is_none() && exit_ip.is_some(),
        error: error.or_else(|| {
          exit_ip
            .is_none()
            .then(|| "The route answered, but the reply had no exit address.".to_string())
        }),
        exit_ip,
        country,
        latency_ms,
      }
    }
  }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Trace {
  ip: Option<String>,
  country: Option<String>,
  latency_ms: u64,
}

async fn trace(dialer: &dyn Dialer) -> Result<Trace, String> {
  let started = Instant::now();
  let text = https::get(dialer, TRACE_HOST, TRACE_PATH).await?;
  let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
  let mut found = parse_trace(&text);
  found.latency_ms = latency_ms;
  Ok(found)
}

/// Pick `ip=` and `loc=` out of the trace text.
fn parse_trace(text: &str) -> Trace {
  let mut found = Trace::default();
  for line in text.lines() {
    if let Some(ip) = line.strip_prefix("ip=") {
      found.ip = ip.trim().parse::<IpAddr>().ok().map(|ip| ip.to_string());
    } else if let Some(loc) = line.strip_prefix("loc=") {
      let loc = loc.trim();
      if loc.len() == 2 && loc.chars().all(|c| c.is_ascii_alphanumeric()) {
        found.country = Some(loc.to_ascii_uppercase());
      }
    }
  }
  found
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::egress::upstream::{DialError, DialErrorKind, DialFuture, Target};

  #[test]
  fn the_trace_gives_the_exit_address_and_country() {
    let text =
      "HTTP/1.1 200 OK\r\n\r\nfl=1\nh=www.cloudflare.com\nip=203.0.113.9\nts=1\nloc=de\nwarp=off\n";
    let found = parse_trace(text);
    assert_eq!(found.ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(found.country.as_deref(), Some("DE"));
    let junk = parse_trace("ip=not an ip\nloc=Germany\n");
    assert_eq!(junk, Trace::default());
  }

  struct Down;

  impl Dialer for Down {
    fn dial<'a>(&'a self, _target: &'a Target) -> DialFuture<'a> {
      Box::pin(async {
        Err(DialError::new(
          DialErrorKind::Unreachable,
          "The route server 192.0.2.1:1080 refused the connection.",
        ))
      })
    }
  }

  #[tokio::test]
  async fn a_dead_route_is_a_failed_check_with_the_route_sentence() {
    let check = run(&Down).await;
    assert!(!check.ok);
    assert_eq!(
      check.error.as_deref(),
      Some("The route server 192.0.2.1:1080 refused the connection.")
    );
    assert!(chrono::DateTime::parse_from_rfc3339(&check.at).is_ok());
  }
}
