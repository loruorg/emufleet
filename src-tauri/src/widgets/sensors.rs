//! Sensor enumeration, reading and injection.
//!
//! The emulator carries a full sensor bank that the guest reads exactly as it
//! would read real silicon, and the console is the only way to drive it. Three
//! sub-commands do all of it, quoted from `help sensor` on Android emulator
//! 36.2.12.0:
//!
//! ```text
//!    sensor status           list all sensors and their status.
//!    sensor get              get sensor values
//!    sensor set              set sensor values
//! ```
//!
//! # The sensor list is discovered, never hardcoded
//!
//! Which sensors exist depends on the AVD's `config.ini` and on the emulator
//! build, so [`parse_status`] reads the running device's own answer. On the
//! machine this was written against, `sensor status` reported **nineteen**
//! sensors — six more than the list usually quoted — and three of them
//! (`heart-rate`, `rgbc-light`, `wrist-tilt`) exist only because a wearable
//! image can turn them on. Hardcoding a list would have hidden them.
//!
//! # Two traps that cost data
//!
//! Both were measured against a live emulator, not read from documentation.
//!
//! 1. **Values are colon-joined, and a space-joined set silently truncates.**
//!    The usage string is `set <sensorname> <value-a>[:<value-b>[:<value-c>]]`.
//!    Sending `sensor set acceleration 1 2 3` answers `OK` — and then
//!    `sensor get acceleration` reads back `1:0:0`. The second and third
//!    values were dropped with no error at all.
//!
//! 2. **A short vector zeroes the axes it omits.** From `0:0:0`, sending
//!    `sensor set acceleration 5` reads back `5:0:0`. There is no
//!    "leave the rest alone" form, so a caller that means to nudge one axis
//!    must send all three or silently flatten the other two.
//!
//! Trap 1 is closed by [`crate::console::Verb::SensorSet`], which joins with
//! `:`. Trap 2 is closed here by [`plan_set`], which refuses a vector whose
//! length does not match the arity the device just reported.
//!
//! # Layering
//!
//! Every parser and planner in this module is pure and takes `&str` or plain
//! data, so the tests below need no emulator. The four `async` functions at the
//! bottom are the only part that touches a device.

use crate::console::{ConsoleError, ConsoleErrorKind, ConsoleTarget, Transport, Verb, pool};
use serde::{Deserialize, Serialize};

/// One sensor as `sensor status` reported it.
///
/// `enabled` is load-bearing rather than cosmetic: a disabled sensor answers
/// `KO: '<name>' sensor is disabled.` to both `get` and `set`, so a UI that
/// offers it anyway produces a failure the user cannot act on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorInfo {
  pub name: String,
  pub enabled: bool,
  /// Axis labels and unit for this sensor, so the list is directly renderable
  /// without a second lookup. Empty for a name this build has never seen.
  pub profile: SensorProfile,
}

/// A reading, as `sensor get <name>` returned it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReading {
  pub name: String,
  /// One value per axis, in the order the emulator printed them. The length is
  /// the sensor's true arity and is what [`plan_set`] validates against.
  pub values: Vec<f64>,
}

/// How a sensor's values should be labelled and what they mean.
///
/// Presentation metadata only. The authoritative arity is whatever
/// [`SensorReading::values`] came back with; this table exists so the UI can
/// put "m/s²" and "X / Y / Z" next to the numbers, and it degrades to a
/// generic profile for a name it has never seen rather than hiding the sensor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorProfile {
  /// Axis labels, e.g. `["X", "Y", "Z"]`. Empty when the name is unknown.
  pub axes: Vec<String>,
  /// Unit symbol, e.g. `m/s²`. `None` when the name is unknown.
  pub unit: Option<String>,
}

/// Everything a sensor panel needs for one device, in one round trip.
///
/// Serialize only: [`Transport`] is a diagnostics-side output type and does not
/// implement `Deserialize`, and this never travels from the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorOverview {
  pub sensors: Vec<SensorInfo>,
  /// Which transport answered. Diagnostics only.
  pub transport: Transport,
}

const XYZ: [&str; 3] = ["X", "Y", "Z"];

/// The measured shape of every sensor this emulator build reports.
///
/// Each arity here was read off a live device with `sensor get`, not inferred
/// from the Android sensor HAL — the console's projection is not always the
/// HAL's. `magnetic-field-uncalibrated` is the clearest case: Android's
/// uncalibrated magnetometer delivers six values (field plus hard-iron bias),
/// but the console reports three.
fn known_profile(name: &str) -> Option<SensorProfile> {
  let (axes, unit): (&[&str], &str) = match name {
    // `acceleration = -9.81:-1.90735e-06:0`
    "acceleration" | "acceleration-uncalibrated" => (&XYZ, "m/s²"),
    // `gyroscope = 0:0:0`
    "gyroscope" | "gyroscope-uncalibrated" => (&XYZ, "rad/s"),
    // `magnetic-field = -5.9:-9.53674e-07:-48.4`
    "magnetic-field" | "magnetic-field-uncalibrated" => (&XYZ, "µT"),
    // `orientation = 0:0:-1.5708`. Radians, and the third value is the one
    // `rotate` moves; see `crate::widgets::posture`.
    "orientation" => (&["Azimuth", "Pitch", "Roll"], "rad"),
    // `temperature = 0`
    "temperature" => (&["Value"], "°C"),
    // `proximity = 1`
    "proximity" => (&["Distance"], "cm"),
    // `light = 0`
    "light" => (&["Illuminance"], "lx"),
    // `pressure = 1013.25`, standard atmosphere.
    "pressure" => (&["Pressure"], "hPa"),
    // `humidity = 0`
    "humidity" => (&["Humidity"], "%"),
    "heart-rate" => (&["Rate"], "bpm"),
    "heading" => (&["Heading"], "°"),
    // Disabled on every non-foldable, so the arity is the hinge angle itself.
    "hinge-angle0" | "hinge-angle1" | "hinge-angle2" => (&["Angle"], "°"),
    "rgbc-light" => (&["Red", "Green", "Blue", "Clear"], "lx"),
    "wrist-tilt" => (&["Tilt"], ""),
    _ => return None,
  };
  Some(SensorProfile {
    axes: axes.iter().map(|axis| (*axis).to_string()).collect(),
    unit: if unit.is_empty() {
      None
    } else {
      Some(unit.to_string())
    },
  })
}

/// Labels and unit for a sensor name.
///
/// Never fails. An unrecognised name gets an empty profile so the UI shows the
/// raw numbers rather than dropping a sensor the emulator does offer.
pub fn profile(name: &str) -> SensorProfile {
  known_profile(name).unwrap_or(SensorProfile {
    axes: Vec::new(),
    unit: None,
  })
}

/// Parse the reply to `sensor status`.
///
/// Verbatim from a live device, one sensor per line and a trailing full stop:
///
/// ```text
/// acceleration: enabled.
/// hinge-angle0: disabled.
/// heading: disabled.
/// OK
/// ```
///
/// Anything that is not a `name: state.` pair is skipped rather than treated as
/// an error, so an emulator that adds a header line or a blank does not blank
/// the whole panel.
pub fn parse_status(text: &str) -> Vec<SensorInfo> {
  let mut sensors = Vec::new();
  for line in text.lines() {
    let line = line.trim();
    if line.is_empty() || line == "OK" || line.starts_with("KO:") {
      continue;
    }
    // `super::key_value` is the shared `key: value` split every widget parser
    // uses, and it already trims both halves.
    let Some((name, state)) = super::key_value(line) else {
      continue;
    };
    // The emulator prints a trailing '.', but nothing guarantees it forever,
    // so strip it if present rather than matching on "enabled.".
    let state = state.trim_end_matches('.').trim();
    if name.is_empty() {
      continue;
    }
    let enabled = match state {
      "enabled" => true,
      "disabled" => false,
      // An unrecognised state is not evidence of either. Skipping keeps a
      // future third state from being reported as "disabled" and greying out a
      // control that in fact works.
      _ => continue,
    };
    sensors.push(SensorInfo {
      profile: profile(name),
      name: name.to_string(),
      enabled,
    });
  }
  sensors
}

/// Parse the reply to `sensor get <name>`.
///
/// Verbatim shapes from a live device:
///
/// ```text
/// acceleration = -9.81:-1.90735e-06:0
/// proximity = 1
/// orientation = -0:0:-3.14159
/// ```
///
/// Note the scientific notation and the signed zero in the third example; both
/// parse as `f64` and both really do come back from the emulator.
pub fn parse_reading(text: &str) -> Result<SensorReading, String> {
  for line in text.lines() {
    let line = line.trim();
    if line.is_empty() || line == "OK" {
      continue;
    }
    if let Some(rest) = line.strip_prefix("KO:") {
      return Err(rest.trim().to_string());
    }
    let Some((name, values)) = line.split_once('=') else {
      continue;
    };
    let name = name.trim();
    if name.is_empty() {
      continue;
    }
    let mut parsed = Vec::new();
    for field in values.trim().split(':') {
      let field = field.trim();
      let value = field.parse::<f64>().map_err(|_| {
        format!("the emulator reported '{field}' for {name}, which is not a number")
      })?;
      if !value.is_finite() {
        return Err(format!(
          "the emulator reported a non-finite value for {name}"
        ));
      }
      parsed.push(value);
    }
    if parsed.is_empty() {
      return Err(format!("the emulator reported no values for {name}"));
    }
    return Ok(SensorReading {
      name: name.to_string(),
      values: parsed,
    });
  }
  Err("the emulator returned no sensor reading".to_string())
}

/// Check a requested value vector against the arity the device just reported.
///
/// This is the guard for the measured trap in the module docs: the console
/// zeroes every axis a short vector omits, and answers `OK` either way. From
/// `0:0:0`, `sensor set acceleration 5` reads back `5:0:0` — two axes lost with
/// no error. Refusing the mismatch here turns silent corruption into a sentence
/// naming the sensor, what it wanted and what it got.
pub fn plan_set(name: &str, arity: usize, requested: &[f64]) -> Result<Vec<f64>, String> {
  if requested.is_empty() {
    return Err(format!("{name} needs at least one value."));
  }
  for value in requested {
    if !value.is_finite() {
      return Err(format!(
        "{name} was given a value that is not a finite number."
      ));
    }
  }
  if arity != 0 && requested.len() != arity {
    return Err(format!(
      "{name} has {arity} value(s) but {} were given. The emulator sets any \
       value you leave out to zero rather than keeping it, so send all {arity}.",
      requested.len()
    ));
  }
  Ok(requested.to_vec())
}

/// Turn the console's own refusal into a sentence naming the device.
///
/// A bare `'hinge-angle0' sensor is disabled.` is true but leaves the user
/// guessing which of six running devices refused, and why they were offered the
/// control at all.
fn explain(device: &str, attempted: &str, error: ConsoleError) -> ConsoleError {
  let message = match error.kind {
    ConsoleErrorKind::Refused => {
      format!("{device} refused {attempted}: {}", error.message)
    }
    ConsoleErrorKind::Timeout => format!(
      "{device} did not answer {attempted} in time. The emulator may be busy \
       booting or saving a snapshot."
    ),
    ConsoleErrorKind::Unsupported => format!(
      "This emulator build has no support for {attempted} on {device}: {}",
      error.message
    ),
    _ => format!("Could not {attempted} on {device}: {}", error.message),
  };
  ConsoleError::new(error.kind, message)
}

/// Every sensor the running device reports, with its enabled state.
pub async fn list(target: &ConsoleTarget, device: &str) -> Result<SensorOverview, ConsoleError> {
  let reply = pool()
    .execute(target, &Verb::SensorStatus)
    .await
    .map_err(|error| explain(device, "list its sensors", error))?;
  Ok(SensorOverview {
    sensors: parse_status(&reply.text()),
    transport: reply.transport,
  })
}

/// Read one sensor.
pub async fn get(
  target: &ConsoleTarget,
  device: &str,
  name: &str,
) -> Result<SensorReading, ConsoleError> {
  let reply = pool()
    .execute(
      target,
      &Verb::SensorGet {
        name: name.to_string(),
      },
    )
    .await
    .map_err(|error| explain(device, &format!("read the {name} sensor"), error))?;
  parse_reading(&reply.text()).map_err(|message| {
    ConsoleError::new(
      ConsoleErrorKind::Refused,
      format!("Could not read the {name} sensor on {device}: {message}"),
    )
  })
}

/// Write one sensor, then read it back.
///
/// The read-back is deliberate rather than decorative. `sensor set` answers a
/// bare `OK` for a request it only partly honoured — that is the whole of trap
/// 2 in the module docs — so the returned reading is the only honest evidence
/// of what the guest will actually see. It also gives the caller the arity used
/// to validate the request in the first place.
pub async fn set(
  target: &ConsoleTarget,
  device: &str,
  name: &str,
  values: &[f64],
) -> Result<SensorReading, ConsoleError> {
  // Read first: the device's own reply is the only authority on how many values
  // this sensor takes, and it is also what proves the sensor is enabled before
  // a write is attempted.
  let current = get(target, device, name).await?;
  let planned = plan_set(name, current.values.len(), values).map_err(|message| {
    ConsoleError::new(
      ConsoleErrorKind::Invalid,
      format!("Could not set the {name} sensor on {device}. {message}"),
    )
  })?;
  pool()
    .execute(
      target,
      &Verb::SensorSet {
        name: name.to_string(),
        values: planned,
      },
    )
    .await
    .map_err(|error| explain(device, &format!("set the {name} sensor"), error))?;
  get(target, device, name).await
}

#[cfg(test)]
mod tests {
  use super::{SensorInfo, parse_reading, parse_status, plan_set, profile};

  /// Captured verbatim from `adb -s emulator-5554 emu sensor status` against
  /// Android emulator 36.2.12.0 running a Pixel_9a AVD. This is the fixture the
  /// parser is held to; inventing one is how a parser passes its tests and
  /// still returns nothing on a real machine.
  const LIVE_STATUS: &str = "acceleration: enabled.\n\
gyroscope: enabled.\n\
magnetic-field: enabled.\n\
orientation: enabled.\n\
temperature: enabled.\n\
proximity: enabled.\n\
light: enabled.\n\
pressure: enabled.\n\
humidity: enabled.\n\
magnetic-field-uncalibrated: enabled.\n\
gyroscope-uncalibrated: enabled.\n\
hinge-angle0: disabled.\n\
hinge-angle1: disabled.\n\
hinge-angle2: disabled.\n\
heart-rate: disabled.\n\
rgbc-light: disabled.\n\
wrist-tilt: disabled.\n\
acceleration-uncalibrated: enabled.\n\
heading: disabled.\n\
OK";

  #[test]
  fn the_live_status_reply_parses_every_sensor() {
    let sensors = parse_status(LIVE_STATUS);
    assert_eq!(sensors.len(), 19, "{sensors:?}");
    assert_eq!(sensors[0].name, "acceleration");
    assert!(sensors[0].enabled);
    assert_eq!(sensors[18].name, "heading");
    assert!(!sensors[18].enabled);
  }

  #[test]
  fn the_status_reply_carries_more_sensors_than_the_usual_list() {
    // The commonly quoted list stops at hinge-angle0. A hardcoded list would
    // have hidden the four below, all of which this build reports.
    let sensors = parse_status(LIVE_STATUS);
    for extra in [
      "hinge-angle1",
      "hinge-angle2",
      "heart-rate",
      "rgbc-light",
      "wrist-tilt",
      "heading",
    ] {
      assert!(
        sensors.iter().any(|sensor| sensor.name == extra),
        "{extra} missing from {sensors:?}"
      );
    }
  }

  #[test]
  fn the_terminator_is_not_mistaken_for_a_sensor() {
    let sensors = parse_status("acceleration: enabled.\nOK");
    assert_eq!(sensors, vec![sensor("acceleration", true)]);
  }

  #[test]
  fn a_refusal_yields_no_sensors_rather_than_a_bogus_one() {
    assert!(parse_status("KO: something went wrong").is_empty());
  }

  #[test]
  fn a_trailing_full_stop_is_optional() {
    // Nothing guarantees the '.' forever, so both forms must read the same.
    assert_eq!(
      parse_status("light: enabled"),
      parse_status("light: enabled.")
    );
  }

  #[test]
  fn an_unknown_state_is_skipped_rather_than_called_disabled() {
    // Reporting a future third state as "disabled" would grey out a control
    // that works.
    assert!(parse_status("light: throttled.").is_empty());
  }

  #[test]
  fn junk_lines_do_not_derail_the_list() {
    let sensors = parse_status("some header\n\nlight: enabled.\n\nOK");
    assert_eq!(sensors, vec![sensor("light", true)]);
  }

  fn sensor(name: &str, enabled: bool) -> SensorInfo {
    SensorInfo {
      profile: profile(name),
      name: name.to_string(),
      enabled,
    }
  }

  #[test]
  fn a_three_axis_reading_parses_with_scientific_notation() {
    // Verbatim from a live device.
    let reading = parse_reading("acceleration = -9.81:-1.90735e-06:0\nOK").expect("parse");
    assert_eq!(reading.name, "acceleration");
    assert_eq!(reading.values.len(), 3);
    assert!((reading.values[0] + 9.81).abs() < 1e-9);
    assert!((reading.values[1] + 1.90735e-06).abs() < 1e-12);
    assert_eq!(reading.values[2], 0.0);
  }

  #[test]
  fn a_single_value_reading_parses() {
    let reading = parse_reading("proximity = 1\nOK").expect("parse");
    assert_eq!(reading.values, vec![1.0]);
  }

  #[test]
  fn a_signed_zero_parses() {
    // `orientation = -0:0:-3.14159` is a real reply after two rotations.
    let reading = parse_reading("orientation = -0:0:-3.14159\nOK").expect("parse");
    assert_eq!(reading.values.len(), 3);
    assert_eq!(reading.values[0], 0.0);
    assert!((reading.values[2] + std::f64::consts::PI).abs() < 1e-4);
  }

  #[test]
  fn a_disabled_sensor_reports_the_emulators_own_words() {
    // Verbatim: `KO: 'hinge-angle0' sensor is disabled.`
    let error = parse_reading("KO: 'hinge-angle0' sensor is disabled.").expect_err("should fail");
    assert_eq!(error, "'hinge-angle0' sensor is disabled.");
  }

  #[test]
  fn an_unknown_sensor_reports_the_emulators_own_words() {
    let error = parse_reading(
      "KO: unknown sensor name: bogus, run 'sensor status' to get available sensors.",
    )
    .expect_err("should fail");
    assert!(error.contains("run 'sensor status'"), "{error}");
  }

  #[test]
  fn a_non_numeric_value_is_reported_rather_than_silently_dropped() {
    let error = parse_reading("light = bright\nOK").expect_err("should fail");
    assert!(error.contains("bright"), "{error}");
    assert!(error.contains("light"), "{error}");
  }

  #[test]
  fn an_empty_reply_is_an_error_not_an_empty_reading() {
    assert!(parse_reading("").is_err());
    assert!(parse_reading("OK").is_err());
  }

  #[test]
  fn plan_set_accepts_a_full_vector() {
    assert_eq!(
      plan_set("acceleration", 3, &[0.0, 9.81, 0.0]).expect("accepted"),
      vec![0.0, 9.81, 0.0]
    );
  }

  #[test]
  fn plan_set_refuses_a_short_vector_because_the_emulator_zeroes_the_rest() {
    // Measured: from 0:0:0, `sensor set acceleration 5` reads back 5:0:0.
    let error = plan_set("acceleration", 3, &[5.0]).expect_err("should refuse");
    assert!(error.contains("acceleration"), "{error}");
    assert!(error.contains("zero"), "{error}");
  }

  #[test]
  fn plan_set_refuses_a_long_vector() {
    assert!(plan_set("proximity", 1, &[1.0, 2.0]).is_err());
  }

  #[test]
  fn plan_set_refuses_an_empty_vector() {
    assert!(plan_set("light", 1, &[]).is_err());
  }

  #[test]
  fn plan_set_refuses_a_non_finite_value() {
    assert!(plan_set("light", 1, &[f64::NAN]).is_err());
    assert!(plan_set("light", 1, &[f64::INFINITY]).is_err());
  }

  #[test]
  fn plan_set_skips_the_arity_check_when_the_arity_is_unknown() {
    // 0 means "the device did not tell us"; refusing everything would be worse
    // than letting the emulator arbitrate.
    assert!(plan_set("mystery", 0, &[1.0, 2.0]).is_ok());
  }

  #[test]
  fn profiles_match_the_arity_measured_on_a_live_device() {
    // Each expectation below was read off `sensor get` on a real emulator.
    for (name, axes) in [
      ("acceleration", 3),
      ("acceleration-uncalibrated", 3),
      ("gyroscope", 3),
      ("gyroscope-uncalibrated", 3),
      ("magnetic-field", 3),
      ("magnetic-field-uncalibrated", 3),
      ("orientation", 3),
      ("temperature", 1),
      ("proximity", 1),
      ("light", 1),
      ("pressure", 1),
      ("humidity", 1),
    ] {
      assert_eq!(profile(name).axes.len(), axes, "{name}");
    }
  }

  #[test]
  fn the_uncalibrated_magnetometer_is_three_values_not_the_hals_six() {
    // Android's uncalibrated magnetometer reports field plus hard-iron bias.
    // The console projects only three, measured as
    // `magnetic-field-uncalibrated = -5.9:-9.53674e-07:-48.4`.
    assert_eq!(profile("magnetic-field-uncalibrated").axes.len(), 3);
  }

  #[test]
  fn orientation_is_labelled_in_radians_because_that_is_what_it_returns() {
    let orientation = profile("orientation");
    assert_eq!(orientation.unit.as_deref(), Some("rad"));
    assert_eq!(orientation.axes, vec!["Azimuth", "Pitch", "Roll"]);
  }

  #[test]
  fn an_unknown_sensor_still_gets_a_profile() {
    // Degrading to empty keeps a sensor a future emulator adds visible.
    let unknown = profile("gravity-well");
    assert!(unknown.axes.is_empty());
    assert!(unknown.unit.is_none());
  }

  #[test]
  fn every_sensor_the_live_device_reports_has_a_profile() {
    for info in parse_status(LIVE_STATUS) {
      assert!(
        !profile(&info.name).axes.is_empty(),
        "{} has no profile",
        info.name
      );
    }
  }
}
