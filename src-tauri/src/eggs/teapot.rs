//! `GET /v1/teapot`: 418 I'm a teapot. Over HTTP/1.1 the body is about ten
//! seconds of ANSI animation, an ASCII teapot with steam rising from its spout
//! and lid, one frame per chunk, each drawn from the cursor home position. An
//! HTTP/1.0 client, which cannot take a chunked body, gets one plain frame.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use std::convert::Infallible;
use std::time::Duration;

/// Width and height of a frame, in characters.
pub const WIDTH: usize = 40;
pub const HEIGHT: usize = 20;
/// Ten seconds at ten frames a second.
pub const FRAMES: usize = 100;
pub const INTERVAL: Duration = Duration::from_millis(100);

const TEAPOT: [&str; 10] = [
  "                 _",
  "               _(_)_",
  "          _.-~`     `~-._",
  "   .-.  .'               '.      _",
  "  / .-\\/                   \\    / )",
  " | |  |                     |__/ /",
  "  \\ \\ |                     |---'",
  "   '.'.\\                   /",
  "       '-._             _.'",
  "           `~-._____.-~`",
];

/// The rows above the teapot where steam can rise.
const SKY: usize = 8;
/// Where the steam leaves the pot: the spout's mouth and the lid.
const SOURCES: [(usize, usize, f32); 2] = [(35, SKY + 3, 0.0), (17, SKY, 2.1)];
pub const MESSAGE: &str = "418 I'm a teapot.";

const CLEAR: &str = "\x1b[2J";
const HOME: &str = "\x1b[H";

fn blank() -> Vec<Vec<char>> {
  vec![vec![' '; WIDTH]; HEIGHT]
}

fn put(grid: &mut [Vec<char>], x: isize, y: isize, c: char) {
  if x < 0 || y < 0 {
    return;
  }
  if let Some(cell) = grid
    .get_mut(y as usize)
    .and_then(|row| row.get_mut(x as usize))
  {
    *cell = c;
  }
}

/// One frame, `HEIGHT` lines of `WIDTH` characters joined by `\n`. `boil`
/// from 0 to 1 sets how much steam there is; the lid rattles when it is high.
pub fn frame(index: usize, boil: f32) -> String {
  let mut grid = blank();
  let t = index as f32;
  let rattle = if boil > 0.7 && index % 6 < 2 { 1 } else { 0 };
  for (row, line) in TEAPOT.iter().enumerate() {
    let shift = if row < 2 { rattle } else { 0 };
    for (col, c) in line.chars().enumerate() {
      if c != ' ' {
        put(&mut grid, (col + shift) as isize, (SKY + row) as isize, c);
      }
    }
  }
  for (sx, sy, phase) in SOURCES {
    // Two strands per source. Puffs climb one row every two frames, with
    // gaps between them, and sway wider as they rise.
    for strand in 0..2 {
      let phase = phase + strand as f32 * 1.7;
      let side = if strand == 0 { -0.5 } else { 0.8 };
      let reach = (boil * sy as f32).round() as usize;
      for rise in 1..=reach.min(sy) {
        let r = rise as f32;
        if (r - t * 0.5 + phase * 3.0).rem_euclid(6.0) >= 3.8 {
          continue;
        }
        let wave = (r * 0.7 - t * 0.35 + phase).sin();
        let slope = (r * 0.7 - t * 0.35 + phase).cos();
        let x = sx as f32 + side + wave * (0.6 + r * 0.25);
        let fade = r / sy as f32;
        let c = if fade > 0.8 {
          '.'
        } else if fade > 0.55 {
          '\''
        } else if slope > 0.0 {
          ')'
        } else {
          '('
        };
        put(&mut grid, x.round() as isize, (sy - rise) as isize, c);
      }
    }
  }
  grid
    .into_iter()
    .map(|row| row.into_iter().collect::<String>())
    .collect::<Vec<_>>()
    .join("\n")
}

/// How much steam frame `index` has: it builds, holds, and dies away.
fn boil_at(index: usize) -> f32 {
  let t = index as f32 / FRAMES as f32;
  (t / 0.3).min(1.0) * ((1.0 - t) / 0.25).min(1.0)
}

/// The last frame: the pot at rest, and the status line.
pub fn final_frame() -> String {
  format!("{}\n{MESSAGE}\n", frame(FRAMES, 0.0))
}

/// The plain single-frame body.
pub fn still() -> String {
  format!("{}\n{MESSAGE}\n", frame(FRAMES / 2, 1.0))
}

/// The chunks of the animated body, in order. The first clears the screen.
pub fn chunk(index: usize) -> Option<String> {
  match index {
    0 => Some(format!("{CLEAR}{HOME}{}\n", frame(0, boil_at(0)))),
    i if i < FRAMES => Some(format!("{HOME}{}\n", frame(i, boil_at(i)))),
    i if i == FRAMES => Some(format!("{HOME}{}", final_frame())),
    _ => None,
  }
}

/// The animated body as a stream of chunks, one every `INTERVAL`.
pub fn stream() -> impl futures_util::Stream<Item = Result<String, Infallible>> + Send {
  futures_util::stream::unfold(0usize, |index| async move {
    let next = chunk(index)?;
    if index > 0 {
      tokio::time::sleep(INTERVAL).await;
    }
    Some((Ok(next), index + 1))
  })
}

/// The 418 answer: animated when the client can take a chunked body.
pub fn response(streaming: bool) -> Response {
  let body = if streaming {
    Body::from_stream(stream())
  } else {
    Body::from(still())
  };
  let mut response = Response::new(body);
  *response.status_mut() = StatusCode::IM_A_TEAPOT;
  response.headers_mut().insert(
    header::CONTENT_TYPE,
    HeaderValue::from_static("text/plain; charset=utf-8"),
  );
  response
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_frame_has_the_exact_size() {
    for index in 0..=FRAMES {
      let text = frame(index, boil_at(index));
      let lines: Vec<&str> = text.split('\n').collect();
      assert_eq!(lines.len(), HEIGHT, "frame {index}");
      for line in lines {
        assert_eq!(line.chars().count(), WIDTH, "frame {index}");
      }
    }
  }

  #[test]
  fn frames_are_stable_and_the_steam_moves() {
    assert_eq!(frame(12, 1.0), frame(12, 1.0));
    assert_ne!(frame(12, 1.0), frame(13, 1.0));
    // Without steam, only the rattle could move anything, and it is off.
    assert_eq!(frame(3, 0.0), frame(40, 0.0));
    let ink = |text: String| text.chars().filter(|c| !c.is_whitespace()).count();
    assert!(ink(frame(30, 1.0)) > ink(frame(30, 0.0)) + 6, "steam shows");
  }

  #[test]
  fn the_body_starts_with_a_clear_and_ends_with_the_status() {
    let first = chunk(0).expect("first");
    assert!(first.starts_with(CLEAR));
    assert!(chunk(1).expect("second").starts_with(HOME));
    let last = chunk(FRAMES).expect("last");
    assert!(last.ends_with(&format!("{MESSAGE}\n")));
    assert_eq!(chunk(FRAMES + 1), None);
    assert!(!still().contains('\x1b'), "the single frame is plain text");
  }

  #[test]
  fn the_steam_builds_and_dies_away() {
    assert!(boil_at(0) < 0.01);
    assert!((boil_at(FRAMES / 2) - 1.0).abs() < f32::EPSILON);
    assert!(boil_at(FRAMES) < 0.01);
  }

  #[tokio::test]
  async fn the_route_needs_the_token_and_answers_418() {
    use crate::api::server::tests::TestServer;
    let server = TestServer::start().await;
    let url = format!("{}/v1/teapot", server.base);
    let refused = TestServer::client().get(&url).send().await.expect("send");
    assert_eq!(refused.status(), 401);

    let mut response = server.get("/v1/teapot").send().await.expect("send");
    assert_eq!(response.status(), 418);
    assert_eq!(
      response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok()),
      Some("text/plain; charset=utf-8")
    );
    // The first frame arrives at once; the rest would take ten seconds.
    let first = response
      .chunk()
      .await
      .expect("chunk")
      .expect("a first chunk");
    assert!(first.starts_with(CLEAR.as_bytes()));
  }

  #[tokio::test]
  async fn an_http_1_0_client_gets_one_plain_frame() {
    let response = crate::api::rest::teapot(axum::http::Version::HTTP_10).await;
    assert_eq!(response.status(), StatusCode::IM_A_TEAPOT);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
      .await
      .expect("body");
    assert_eq!(String::from_utf8_lossy(&body), still());
  }

  #[test]
  fn the_route_is_not_in_the_openapi_document() {
    let doc = crate::api::rest::openapi_document(1).to_string();
    assert!(!doc.contains("teapot"));
  }
}
