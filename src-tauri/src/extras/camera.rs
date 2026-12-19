//! The source of the front and back camera of a device, in its `config.ini`
//! (`hw.camera.front`, `hw.camera.back`). The emulator reads them at start,
//! so a change applies at the next start.
//!
//! The values, from `emulator -help-camera-back` (emulator 36.6.11) and from
//! the AVDs Android Studio writes:
//!
//! ```text
//!    emulated     camera will be emulated using software ('fake') camera emulation
//!    webcam<N>    camera will be emulated using a webcamera connected to the host
//!    none         camera emulation will be disabled
//!    virtualscene a 3D room to move through (back camera only)
//! ```
//!
//! `emulator -webcam-list` names the host webcams. On this machine:
//!
//! ```text
//! List of web cameras connected to the computer:
//!  Camera 'webcam0' is connected to device 'MacBook Pro Camera' on channel 0 using pixel format 'YV12'
//! ```

use crate::avd::ini::IniFile;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

pub const FRONT_KEY: &str = "hw.camera.front";
pub const BACK_KEY: &str = "hw.camera.back";

/// `-webcam-list` opens every camera to name it, which can take seconds.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a camera's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CameraSource {
  Emulated,
  VirtualScene,
  /// A host webcam, by the emulator's name for it: `webcam0`, `webcam1`.
  Webcam {
    id: String,
  },
  None,
}

/// Which way a camera faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Facing {
  Front,
  Back,
}

impl Facing {
  fn key(self) -> &'static str {
    match self {
      Self::Front => FRONT_KEY,
      Self::Back => BACK_KEY,
    }
  }

  /// What the emulator uses when the key is missing: its own defaults in
  /// `hardware-properties.ini`.
  fn default_source(self) -> CameraSource {
    match self {
      Self::Front => CameraSource::None,
      Self::Back => CameraSource::Emulated,
    }
  }
}

/// Both cameras of a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cameras {
  pub front: CameraSource,
  pub back: CameraSource,
}

/// A host webcam the emulator can use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Webcam {
  /// The emulator's name: `webcam0`.
  pub id: String,
  /// The host's name: `MacBook Pro Camera`.
  pub name: String,
}

fn is_webcam_id(id: &str) -> bool {
  id.strip_prefix("webcam")
    .is_some_and(|n| !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit()))
}

/// Read one `config.ini` value. A value this build does not know is read as
/// emulated, which is what the emulator falls back to. Pure.
pub fn parse(value: Option<&str>, facing: Facing) -> CameraSource {
  let Some(value) = value.map(str::trim) else {
    return facing.default_source();
  };
  match value.to_ascii_lowercase().as_str() {
    "emulated" => CameraSource::Emulated,
    "virtualscene" if facing == Facing::Back => CameraSource::VirtualScene,
    "none" => CameraSource::None,
    id if is_webcam_id(id) => CameraSource::Webcam { id: id.to_string() },
    _ => CameraSource::Emulated,
  }
}

/// The `config.ini` value for a source, or why it cannot be used. Pure.
pub fn to_ini(source: &CameraSource, facing: Facing) -> Result<String, String> {
  match source {
    CameraSource::Emulated => Ok("emulated".to_string()),
    CameraSource::VirtualScene if facing == Facing::Back => Ok("virtualscene".to_string()),
    CameraSource::VirtualScene => Err("The virtual scene is for the back camera only.".to_string()),
    CameraSource::None => Ok("none".to_string()),
    CameraSource::Webcam { id } if is_webcam_id(id) => Ok(id.clone()),
    CameraSource::Webcam { id } => Err(format!(
      "{id:?} is not a webcam name. Use a name from the webcam list, such as webcam0."
    )),
  }
}

/// Both cameras from a parsed `config.ini`. Pure.
pub fn from_ini(config: &IniFile) -> Cameras {
  Cameras {
    front: parse(config.get(FRONT_KEY), Facing::Front),
    back: parse(config.get(BACK_KEY), Facing::Back),
  }
}

/// Write both cameras into a parsed `config.ini`. Pure.
pub fn apply(config: &mut IniFile, cameras: &Cameras) -> Result<(), String> {
  for (facing, source) in [
    (Facing::Front, &cameras.front),
    (Facing::Back, &cameras.back),
  ] {
    config.set(facing.key(), &to_ini(source, facing)?)?;
  }
  Ok(())
}

/// The cameras of the AVD in `avd_dir`.
pub fn read(avd_dir: &Path) -> Result<Cameras, String> {
  Ok(from_ini(&IniFile::load(
    &crate::avd::edit::config_ini_path(avd_dir),
  )?))
}

/// Change the cameras of the AVD in `avd_dir`. Only the two keys change.
pub fn write(avd_dir: &Path, cameras: &Cameras) -> Result<Cameras, String> {
  let path = crate::avd::edit::config_ini_path(avd_dir);
  let mut config = IniFile::load(&path)?;
  apply(&mut config, cameras)?;
  config.save(&path)?;
  Ok(from_ini(&config))
}

/// Read the reply of `emulator -webcam-list`. Pure.
pub fn parse_webcam_list(text: &str) -> Vec<Webcam> {
  text
    .lines()
    .filter_map(|line| {
      let rest = line.trim().strip_prefix("Camera '")?;
      let (id, rest) = rest.split_once('\'')?;
      let name = rest
        .split_once("device '")
        .and_then(|(_, name)| name.split_once('\''))
        .map_or(id, |(name, _)| name);
      is_webcam_id(id).then(|| Webcam {
        id: id.to_string(),
        name: name.to_string(),
      })
    })
    .collect()
}

/// The webcams of this host, as the emulator names them.
pub fn list_webcams(sdk_path: &Path) -> Result<Vec<Webcam>, String> {
  let mut command = crate::runtime::proc::hidden_command(crate::sdk::get_emulator_path(sdk_path));
  command.arg("-webcam-list");
  let captured = crate::runtime::proc::capture(command, LIST_TIMEOUT)
    .map_err(|error| format!("The emulator could not list the webcams: {error}"))?;
  Ok(parse_webcam_list(&captured.combined_text()))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn each_value_reads_as_its_source() {
    assert_eq!(
      parse(Some("emulated"), Facing::Front),
      CameraSource::Emulated
    );
    assert_eq!(
      parse(Some("virtualscene"), Facing::Back),
      CameraSource::VirtualScene
    );
    assert_eq!(parse(Some("none"), Facing::Back), CameraSource::None);
    assert_eq!(
      parse(Some("webcam1"), Facing::Front),
      CameraSource::Webcam {
        id: "webcam1".to_string()
      }
    );
    assert_eq!(
      parse(None, Facing::Front),
      CameraSource::None,
      "emulator default"
    );
    assert_eq!(
      parse(None, Facing::Back),
      CameraSource::Emulated,
      "emulator default"
    );
    assert_eq!(
      parse(Some("virtualscene"), Facing::Front),
      CameraSource::Emulated,
      "no virtual scene on the front"
    );
    assert_eq!(
      parse(Some("videoplayback"), Facing::Back),
      CameraSource::Emulated
    );
  }

  #[test]
  fn a_source_writes_back_as_the_value_it_was_read_from() {
    for (value, facing) in [
      ("emulated", Facing::Front),
      ("none", Facing::Front),
      ("webcam0", Facing::Front),
      ("virtualscene", Facing::Back),
      ("webcam12", Facing::Back),
    ] {
      assert_eq!(
        to_ini(&parse(Some(value), facing), facing).as_deref(),
        Ok(value)
      );
    }
  }

  #[test]
  fn a_source_the_camera_cannot_use_is_refused() {
    assert!(to_ini(&CameraSource::VirtualScene, Facing::Front).is_err());
    for id in [
      "webcam",
      "cam0",
      "webcam0;rm",
      "webcam-1",
      "webcam0\nhw.ramSize=1",
      "webcam1234",
    ] {
      assert!(
        to_ini(&CameraSource::Webcam { id: id.to_string() }, Facing::Back).is_err(),
        "{id:?}"
      );
    }
  }

  #[test]
  fn only_the_two_camera_keys_change() {
    let mut config =
      IniFile::parse("hw.ramSize=2048\r\nhw.camera.back=virtualscene\r\nhw.lcd.width=1080\r\n");
    apply(
      &mut config,
      &Cameras {
        front: CameraSource::Webcam {
          id: "webcam0".to_string(),
        },
        back: CameraSource::None,
      },
    )
    .expect("apply");
    assert_eq!(
      config.to_string_lossless(),
      "hw.ramSize=2048\r\nhw.camera.back=none\r\nhw.lcd.width=1080\r\nhw.camera.front=webcam0\r\n"
    );
  }

  #[test]
  fn the_webcam_list_names_each_camera() {
    let text = "List of web cameras connected to the computer:\n Camera 'webcam0' is connected to device 'MacBook Pro Camera' on channel 0 using pixel format 'YV12'\n Camera 'webcam1' is connected to device 'USB Camera' on channel 1 using pixel format 'BGR4'\n\n";
    assert_eq!(
      parse_webcam_list(text),
      vec![
        Webcam {
          id: "webcam0".to_string(),
          name: "MacBook Pro Camera".to_string()
        },
        Webcam {
          id: "webcam1".to_string(),
          name: "USB Camera".to_string()
        },
      ]
    );
    assert!(parse_webcam_list("List of web cameras connected to the computer:\n").is_empty());
  }

  #[test]
  fn the_cameras_round_trip_through_a_file() {
    let dir = tempfile::tempdir().expect("temp");
    std::fs::write(dir.path().join("config.ini"), "hw.camera.front=emulated\n").expect("write");
    let written = write(
      dir.path(),
      &Cameras {
        front: CameraSource::None,
        back: CameraSource::VirtualScene,
      },
    )
    .expect("write");
    assert_eq!(read(dir.path()).expect("read"), written);
    assert_eq!(written.back, CameraSource::VirtualScene);
  }
}
