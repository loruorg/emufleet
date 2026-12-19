//! A route check: one HTTPS request and one TLS handshake through the route.
//!
//! 1. `GET https://www.cloudflare.com/cdn-cgi/trace`, which answers with the
//!    address the request came from (`ip=`) and its country (`loc=`). The
//!    time for the whole request is the latency.
//! 2. A TLS handshake with `1.1.1.1:853` as `one.one.one.one`. When it
//!    succeeds, encrypted DNS works through the route.
//!
//! Both run at once, inside one budget.

use super::model::RouteCheck;
use super::upstream::{DialError, Dialer, Target};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The whole check, both parts.
pub const BUDGET: Duration = Duration::from_secs(15);
const TRACE_HOST: &str = "www.cloudflare.com";
const TRACE_PATH: &str = "/cdn-cgi/trace";
const MAX_TRACE_BYTES: usize = 64 * 1024;

/// Check a route through its dialer. Never fails: a failure is a check with
/// `ok: false` and a sentence.
pub async fn run(dialer: &dyn Dialer) -> RouteCheck {
  let started = chrono::Utc::now().to_rfc3339();
  let work = async { tokio::join!(trace(dialer), encrypted_dns(dialer)) };
  match tokio::time::timeout(BUDGET, work).await {
    Err(_) => RouteCheck {
      at: started,
      ok: false,
      exit_ip: None,
      country: None,
      latency_ms: None,
      dns_reachable: None,
      error: Some(format!(
        "The route did not answer within {} seconds.",
        BUDGET.as_secs()
      )),
    },
    Ok((trace, dns)) => {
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
        dns_reachable: Some(dns),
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
  let target = Target::Domain(TRACE_HOST.to_string(), 443);
  let stream = dialer
    .dial(&target)
    .await
    .map_err(|e: DialError| e.message)?;
  let tls = super::dial::tls_connector().map_err(|e| e.message)?;
  let mut stream = tls
    .connect(TRACE_HOST, stream)
    .await
    .map_err(|e| format!("The TLS handshake with {TRACE_HOST} through the route failed: {e}."))?;
  let request = format!(
    "GET {TRACE_PATH} HTTP/1.1\r\nHost: {TRACE_HOST}\r\nUser-Agent: EmuFleet\r\nAccept: text/plain\r\nConnection: close\r\n\r\n"
  );
  let failed =
    |e: std::io::Error| format!("The request to {TRACE_HOST} through the route failed: {e}.");
  stream.write_all(request.as_bytes()).await.map_err(failed)?;
  let mut body = Vec::new();
  let mut chunk = [0u8; 4096];
  loop {
    let read = stream.read(&mut chunk).await.map_err(failed)?;
    if read == 0 || body.len() > MAX_TRACE_BYTES {
      break;
    }
    body.extend_from_slice(&chunk[..read]);
  }
  let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
  let text = String::from_utf8_lossy(&body);
  let status = text
    .lines()
    .next()
    .and_then(|line| line.split_whitespace().nth(1))
    .and_then(|code| code.parse::<u16>().ok());
  if status != Some(200) {
    return Err(format!(
      "{TRACE_HOST} answered through the route with HTTP {}.",
      status.map_or_else(|| "nothing".to_string(), |s| s.to_string())
    ));
  }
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

async fn encrypted_dns(dialer: &dyn Dialer) -> bool {
  let target = Target::Ip(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 853));
  let Ok(stream) = dialer.dial(&target).await else {
    return false;
  };
  let Ok(tls) = super::dial::tls_connector() else {
    return false;
  };
  tls.connect(super::guard::DOT_HOST, stream).await.is_ok()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::egress::upstream::{DialErrorKind, DialFuture};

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
    assert_eq!(check.dns_reachable, Some(false));
    assert_eq!(
      check.error.as_deref(),
      Some("The route server 192.0.2.1:1080 refused the connection.")
    );
    assert!(chrono::DateTime::parse_from_rfc3339(&check.at).is_ok());
  }
}
