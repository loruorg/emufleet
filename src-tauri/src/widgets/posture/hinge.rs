//! Which posture a foldable is in, read from its hinge angles.
//!
//! The console sets a posture (`posture <id>`) but has no verb that reads one
//! back. The hinge sensors do read back (`sensor get hinge-angle0`), and the
//! AVD's `config.ini` holds the table that turns angles into a posture. The
//! table EmuFleet writes for a foldable (see `avd_manager::hinge_lines`):
//!
//! ```text
//! hw.sensor.posture_list=1, 2, 3
//! hw.sensor.hinge_angles_posture_definitions=0-30, 30-150, 150-180
//! ```
//!
//! Item `n` of the list is the posture id for range `n`. The ids are the
//! console's own (see [`super::supported_postures`]). For a device with more
//! than one hinge this module reads one range per hinge, joined with `&`. That
//! form is not measured: a table it cannot read gives no posture, and the
//! hinge angles still show.

use super::supported_postures;
use crate::avd::edit;
use crate::avd::ini::IniFile;
use crate::console::verb::Posture;
use crate::paths;
use serde::{Deserialize, Serialize};

const POSTURE_LIST: &str = "hw.sensor.posture_list";
const POSTURE_RANGES: &str = "hw.sensor.hinge_angles_posture_definitions";

/// One hinge sensor and its angle in degrees, as the device reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HingeAngle {
  pub name: String,
  pub degrees: f64,
}

/// A foldable's posture, read back from the device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostureState {
  /// Each enabled hinge sensor and its angle. Empty on a phone.
  pub hinges: Vec<HingeAngle>,
  /// The posture that holds every angle, by the AVD's own table. `None` when
  /// the AVD has no table, or no row holds the angles.
  pub posture: Option<Posture>,
}

/// One posture and the angle range each hinge must be in for it.
#[derive(Debug, Clone, PartialEq)]
struct Row {
  posture: Posture,
  /// Inclusive `(low, high)` in degrees, one per hinge.
  ranges: Vec<(f64, f64)>,
}

/// The AVD's table from hinge angles to postures. Empty when the AVD has none.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PostureTable {
  rows: Vec<Row>,
}

/// `30-150` as `(30.0, 150.0)`.
fn parse_range(text: &str) -> Option<(f64, f64)> {
  let (low, high) = text.trim().split_once('-')?;
  let low = low.trim().parse::<f64>().ok()?;
  let high = high.trim().parse::<f64>().ok()?;
  (low.is_finite() && high.is_finite() && low <= high).then_some((low, high))
}

impl PostureTable {
  /// Parse the two `config.ini` values. `None` when they do not line up: a
  /// table read wrong would name the wrong posture.
  pub fn parse(posture_list: &str, definitions: &str) -> Option<Self> {
    let known = supported_postures();
    let postures = posture_list
      .split(',')
      .map(|id| {
        let id = id.trim().parse::<u8>().ok()?;
        known
          .iter()
          .find(|option| option.id == id)
          .map(|option| option.posture)
      })
      .collect::<Option<Vec<Posture>>>()?;
    let ranges = definitions
      .split(',')
      .map(|row| row.split('&').map(parse_range).collect::<Option<Vec<_>>>())
      .collect::<Option<Vec<Vec<(f64, f64)>>>>()?;
    if postures.is_empty() || postures.len() != ranges.len() {
      return None;
    }
    Some(Self {
      rows: postures
        .into_iter()
        .zip(ranges)
        .map(|(posture, ranges)| Row { posture, ranges })
        .collect(),
    })
  }

  /// The table in this AVD's `config.ini`. Empty when the file or the keys
  /// are missing or unreadable.
  pub fn load(avd_name: &str) -> Self {
    let path = edit::config_ini_path(&edit::avd_dir(&paths::devices_dir(), avd_name));
    let Ok(ini) = IniFile::load(&path) else {
      return Self::default();
    };
    match (ini.get(POSTURE_LIST), ini.get(POSTURE_RANGES)) {
      (Some(list), Some(definitions)) => Self::parse(list, definitions).unwrap_or_default(),
      _ => Self::default(),
    }
  }

  /// The first posture whose ranges hold every angle.
  pub fn posture_for(&self, angles: &[f64]) -> Option<Posture> {
    self
      .rows
      .iter()
      .find(|row| {
        row.ranges.len() == angles.len()
          && row
            .ranges
            .iter()
            .zip(angles)
            .all(|((low, high), angle)| (*low..=*high).contains(angle))
      })
      .map(|row| row.posture)
  }
}

#[cfg(test)]
mod tests {
  use super::{HingeAngle, PostureState, PostureTable};
  use crate::console::verb::Posture;

  /// The table `avd_manager::hinge_lines` writes for every foldable.
  fn book() -> PostureTable {
    PostureTable::parse("1, 2, 3", "0-30, 30-150, 150-180").expect("parse")
  }

  #[test]
  fn the_table_emufleet_writes_names_each_posture() {
    let table = book();
    assert_eq!(table.posture_for(&[10.0]), Some(Posture::Closed));
    assert_eq!(table.posture_for(&[90.0]), Some(Posture::HalfOpened));
    assert_eq!(table.posture_for(&[180.0]), Some(Posture::Opened));
  }

  #[test]
  fn a_shared_edge_goes_to_the_first_row() {
    assert_eq!(book().posture_for(&[30.0]), Some(Posture::Closed));
    assert_eq!(book().posture_for(&[150.0]), Some(Posture::HalfOpened));
  }

  #[test]
  fn an_angle_outside_every_range_has_no_posture() {
    assert_eq!(book().posture_for(&[200.0]), None);
  }

  #[test]
  fn the_wrong_number_of_angles_has_no_posture() {
    assert_eq!(book().posture_for(&[]), None);
    assert_eq!(book().posture_for(&[90.0, 90.0]), None);
  }

  #[test]
  fn two_hinges_read_one_range_each() {
    let table = PostureTable::parse("1, 3", "0-30&0-30, 150-180&150-180").expect("parse");
    assert_eq!(table.posture_for(&[10.0, 20.0]), Some(Posture::Closed));
    assert_eq!(table.posture_for(&[170.0, 10.0]), None);
  }

  #[test]
  fn a_table_that_does_not_line_up_is_refused() {
    assert!(PostureTable::parse("1, 2", "0-30").is_none());
    assert!(PostureTable::parse("1, 9", "0-30, 30-180").is_none());
    assert!(PostureTable::parse("1", "thirty-ninety").is_none());
    assert!(PostureTable::parse("1", "90-30").is_none());
    assert!(PostureTable::parse("", "").is_none());
  }

  #[test]
  fn an_empty_table_names_nothing() {
    assert_eq!(PostureTable::default().posture_for(&[90.0]), None);
  }

  #[test]
  fn the_state_serialises_for_the_frontend() {
    let state = PostureState {
      hinges: vec![HingeAngle {
        name: "hinge-angle0".to_string(),
        degrees: 90.0,
      }],
      posture: Some(Posture::HalfOpened),
    };
    let json = serde_json::to_value(&state).expect("serialize");
    assert_eq!(json["posture"], "half-opened");
    assert_eq!(json["hinges"][0]["degrees"], 90.0);
  }
}
