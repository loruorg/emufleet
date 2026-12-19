//! A short form of a route's path, so a map can draw the whole route before
//! it plays.
//!
//! Made once per load, not on each status read: a route can hold 200 000
//! points, and a plot a few hundred pixels wide cannot show more than a few
//! hundred of them.

use super::route::RoutePoint;
use serde::{Deserialize, Serialize};

/// Most points in a preview: about two for each pixel of the location plot.
pub const MAX_PREVIEW_POINTS: usize = 500;

/// One point of a preview.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathPoint {
  pub latitude: f64,
  pub longitude: f64,
}

impl From<&RoutePoint> for PathPoint {
  fn from(point: &RoutePoint) -> Self {
    Self {
      latitude: point.latitude,
      longitude: point.longitude,
    }
  }
}

/// A loaded route's path, made short.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutePreview {
  /// The `RouteSummary::id` of the route this shows.
  pub route_id: u64,
  pub points: Vec<PathPoint>,
}

/// At most `limit` of `points`, evenly spaced along the list. The first and
/// the last point are always kept, so the line starts and ends where the
/// route does.
pub fn downsample(points: &[RoutePoint], limit: usize) -> Vec<PathPoint> {
  let limit = limit.max(2);
  if points.len() <= limit {
    return points.iter().map(PathPoint::from).collect();
  }
  let last = points.len() - 1;
  let step = last.div_ceil(limit - 1);
  let mut out: Vec<PathPoint> = points.iter().step_by(step).map(PathPoint::from).collect();
  if !last.is_multiple_of(step) {
    out.push(PathPoint::from(&points[last]));
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::widgets::geo::route::fixtures::point;

  fn line(count: usize) -> Vec<RoutePoint> {
    (0..count)
      .map(|index| point(index as f64 / count as f64, 0.0))
      .collect()
  }

  #[test]
  fn a_short_route_is_kept_whole() {
    let points = line(12);
    let preview = downsample(&points, MAX_PREVIEW_POINTS);
    assert_eq!(preview.len(), 12);
    assert_eq!(preview[3], PathPoint::from(&points[3]));
  }

  #[test]
  fn a_long_route_is_cut_to_the_limit_and_keeps_both_ends() {
    for count in [501, 502, 1000, 1001, 86_401, 200_000] {
      let points = line(count);
      let preview = downsample(&points, MAX_PREVIEW_POINTS);
      assert!(
        preview.len() <= MAX_PREVIEW_POINTS,
        "{count} points gave {}",
        preview.len()
      );
      assert!(preview.len() > MAX_PREVIEW_POINTS / 2, "{count}");
      assert_eq!(preview[0], PathPoint::from(&points[0]));
      assert_eq!(
        preview.last().copied(),
        Some(PathPoint::from(&points[count - 1]))
      );
    }
  }

  #[test]
  fn the_preview_keeps_the_order_of_the_route() {
    let preview = downsample(&line(5_000), MAX_PREVIEW_POINTS);
    for pair in preview.windows(2) {
      assert!(pair[1].latitude > pair[0].latitude);
    }
  }

  #[test]
  fn an_empty_route_has_an_empty_preview() {
    assert!(downsample(&[], MAX_PREVIEW_POINTS).is_empty());
  }

  #[test]
  fn a_preview_serialises_with_the_names_the_frontend_reads() {
    let json = serde_json::to_string(&RoutePreview {
      route_id: 7,
      points: vec![PathPoint {
        latitude: 1.0,
        longitude: 2.0,
      }],
    })
    .expect("serialize");
    assert_eq!(
      json,
      r#"{"routeId":7,"points":[{"latitude":1.0,"longitude":2.0}]}"#
    );
  }
}
