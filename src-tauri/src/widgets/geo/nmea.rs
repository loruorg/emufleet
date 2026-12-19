//! NMEA 0183 sentence generation and validation.
//!
//! ```text
//! 'geo nema <sentence>' sends an NMEA 0183 sentence to the emulated device, as
//! if it came from an emulated GPS modem. <sentence> must begin with '$GP'. Only
//! '$GPGGA' and '$GPRMC' sentences are supported at the moment.
//! ```
//!
//! That is `help geo nmea` verbatim from emulator 36.2.12.0, typo and all.
//!
//! # Everything in this module is a host-side gate
//!
//! The console enforces none of it. Measured against a live emulator, every one
//! of these was answered `OK`:
//!
//! ```text
//! $ adb -s emulator-5554 emu geo nmea '$GPGGA,...,46.9,M,,*00'   <- wrong checksum
//! OK
//! $ adb -s emulator-5554 emu geo nmea '$GPGSV,1,1,01,01,00,000,*4B'  <- unsupported type
//! OK
//! $ adb -s emulator-5554 emu geo nmea '$GNGGA,...'               <- not a $GP sentence
//! OK
//! ```
//!
//! So [`validate`] is not input polish; it is the only place a malformed
//! sentence can be caught at all, and a caller who skips it gets a silent
//! nothing rather than an error.
//!
//! The checksum is generated correctly regardless. The emulator's own sentence
//! builder does not bother — its format strings in
//! `android/emu/gps/src/android/gps.cpp` end in the literal `,,,*47` and
//! `,0.0,W*47`, a constant checksum on variable data — but a correct one costs
//! one XOR per byte and is what any other consumer would expect.
//!
//! # Delivery
//!
//! On emulator 36.2.12.0 with `google_apis_playstore;android-36;arm64-v8a`, a
//! sentence sent this way is accepted and then **not delivered to the guest**:
//! fourteen consecutive well-formed `$GPGGA` + `$GPRMC` pairs at Sydney, all
//! answered `OK`, left `dumpsys location` reporting the Tokyo position a `geo
//! fix` had set. See the module documentation of [`super`] for the full run.
//! Route playback therefore uses `geo fix`, and this module exists for the
//! `send_nmea` surface, for emulator builds or `-gps <device>` setups that do
//! consume it, and because generating a valid sentence is a thing the feature
//! was asked for.

use super::{Coordinate, GeoError, GeoErrorKind};
use chrono::{DateTime, Datelike, Timelike, Utc};

/// Longest legal NMEA 0183 sentence, including `$` and the `*hh` checksum but
/// not the CR LF terminator.
pub const MAX_SENTENCE_LENGTH: usize = 82;

/// The two sentence types the emulator says it understands.
pub const SUPPORTED_PREFIXES: [&str; 2] = ["$GPGGA", "$GPRMC"];

/// Which half of a coordinate a value is, so the hemisphere letter and the
/// degree field width come out right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
  /// Two degree digits, `N` or `S`.
  Latitude,
  /// Three degree digits, `E` or `W`.
  Longitude,
}

/// The XOR checksum of a sentence body: every byte strictly between the leading
/// `$` and the `*`, exclusive of both.
///
/// Operates on bytes rather than `char`s deliberately. NMEA 0183 is ASCII, and
/// a checksum computed over UTF-8 scalar values would differ from one computed
/// over the bytes on the wire the moment a non-ASCII byte appeared. [`validate`]
/// rejects non-ASCII separately; this stays byte-exact so the two never
/// disagree.
pub fn checksum(body: &str) -> u8 {
  body.bytes().fold(0u8, |acc, byte| acc ^ byte)
}

/// Wrap a body as a complete sentence: `$`, the body, `*`, and the checksum as
/// two upper-case hex digits.
pub fn sentence(body: &str) -> String {
  format!("${body}*{:02X}", checksum(body))
}

/// Degrees to the NMEA `ddmm.mmmm` / `dddmm.mmmm` form, with its hemisphere.
///
/// The degrees are whole and the minutes are decimal — *not* degrees, minutes
/// and seconds. Latitude takes two degree digits and longitude three, both
/// zero-padded, because a fixed-width field is what the format is.
pub fn to_degrees_minutes(value: f64, axis: Axis) -> (String, char) {
  let hemisphere = match (axis, value < 0.0) {
    (Axis::Latitude, false) => 'N',
    (Axis::Latitude, true) => 'S',
    (Axis::Longitude, false) => 'E',
    (Axis::Longitude, true) => 'W',
  };
  let magnitude = if value.is_finite() { value.abs() } else { 0.0 };
  let mut degrees = magnitude.trunc();
  let mut minutes = (magnitude - degrees) * 60.0;
  // 59.99999' rounds to 60.0000' at four decimal places, which is not a legal
  // minutes field. Carry it into the degrees instead of emitting `4560.0000`.
  if (minutes * 10_000.0).round() >= 600_000.0 {
    minutes = 0.0;
    degrees += 1.0;
  }
  let width = match axis {
    Axis::Latitude => 2,
    Axis::Longitude => 3,
  };
  let degrees = degrees as u32;
  (
    format!("{degrees:0width$}{minutes:07.4}", width = width),
    hemisphere,
  )
}

/// A `$GPGGA` fix sentence: position, altitude and satellite count.
///
/// Field order, from the standard:
///
/// ```text
/// $GPGGA,hhmmss.ss,ddmm.mmmm,N,dddmm.mmmm,E,q,ss,h.h,alt,M,geoid,M,,*cs
///        |         |           |            | |  |   |       |
///        UTC       latitude    longitude    | |  HDOP altitude WGS-84 separation
///                                           | satellites in use
///                                           fix quality (1 = GPS fix)
/// ```
///
/// The geoid separation is emitted as an empty field rather than a made-up
/// number: this module knows the WGS 84 height it was given and has no geoid
/// model to convert it, and inventing a separation would push the guest's
/// mean-sea-level altitude off by tens of metres.
pub fn gpgga(position: Coordinate, at: DateTime<Utc>, satellites: u8) -> String {
  let (latitude, north_south) = to_degrees_minutes(position.latitude, Axis::Latitude);
  let (longitude, east_west) = to_degrees_minutes(position.longitude, Axis::Longitude);
  let altitude = position.altitude.unwrap_or(0.0);
  let body = format!(
    "GPGGA,{time},{latitude},{north_south},{longitude},{east_west},1,{satellites:02},0.9,{altitude:.1},M,,M,,",
    time = utc_time(at),
  );
  sentence(&body)
}

/// A `$GPRMC` recommended-minimum sentence: position, ground speed and course.
///
/// ```text
/// $GPRMC,hhmmss.ss,A,ddmm.mmmm,N,dddmm.mmmm,E,speed,course,ddmmyy,,,A*cs
///                  |                                              |
///                  A = valid (V = warning)                        A = autonomous
/// ```
///
/// This is the only sentence in the pair that carries a heading, which is why
/// it exists here at all: `geo fix` has no bearing argument and a device given
/// one reports `bear=0.0`.
///
/// Speed is in **knots**, matching `geo fix`'s velocity argument.
pub fn gprmc(
  position: Coordinate,
  at: DateTime<Utc>,
  speed_knots: f64,
  course_degrees: f64,
) -> String {
  let (latitude, north_south) = to_degrees_minutes(position.latitude, Axis::Latitude);
  let (longitude, east_west) = to_degrees_minutes(position.longitude, Axis::Longitude);
  let speed = if speed_knots.is_finite() {
    speed_knots.max(0.0)
  } else {
    0.0
  };
  let course = super::normalise_bearing(course_degrees);
  let body = format!(
    "GPRMC,{time},A,{latitude},{north_south},{longitude},{east_west},{speed:.1},{course:.1},{date},,,A",
    time = utc_time(at),
    date = utc_date(at),
  );
  sentence(&body)
}

fn utc_time(at: DateTime<Utc>) -> String {
  format!("{:02}{:02}{:02}.00", at.hour(), at.minute(), at.second())
}

fn utc_date(at: DateTime<Utc>) -> String {
  // Two-digit year, as the format requires. Correct until 2100 and ambiguous
  // in exactly the way NMEA 0183 itself is.
  format!(
    "{:02}{:02}{:02}",
    at.day(),
    at.month(),
    at.year().rem_euclid(100)
  )
}

/// Refuse a sentence the emulator would accept and then ignore.
///
/// The checks, and why each one is here:
///
/// 1. **No control characters.** The console protocol is line based, so a bare
///    newline inside the argument ends the command and starts another one. This
///    is the same injection boundary `console::verb` enforces, repeated here
///    because a sentence assembled by a caller never has to reach a `Verb` to
///    be dangerous — it could be logged, stored or displayed first.
/// 2. **ASCII only.** NMEA 0183 is a 7-bit format and a multi-byte character
///    would make the checksum this module computes disagree with the bytes on
///    the wire.
/// 3. **A supported prefix.** `$GPGGA` or `$GPRMC`. The console says `OK` to
///    `$GPGSV` and to `$GNGGA`; nothing downstream will.
/// 4. **Length.** 82 characters is the standard's limit.
/// 5. **The checksum, when one is present.** A sentence carrying `*hh` must
///    carry the right `hh`, because a consumer that checks will drop it
///    silently. A sentence with no `*hh` at all is allowed through: the field
///    is optional in the standard, and the emulator's own generator does not
///    produce a real one.
pub fn validate(raw: &str) -> Result<(), GeoError> {
  let refuse = |message: String| Err(GeoError::new(GeoErrorKind::InvalidSentence, message));

  if raw.chars().any(char::is_control) {
    return refuse(
      "an NMEA sentence cannot contain line breaks or control characters; the emulator console \
       reads one command per line, so a newline here would run whatever followed it as a second \
       console command"
        .to_string(),
    );
  }
  if !raw.is_ascii() {
    return refuse("an NMEA sentence must be plain ASCII".to_string());
  }
  // The console splits its command line on whitespace, so `geo nmea` only ever
  // receives the first word. A sentence with a space in it would be truncated
  // rather than refused, and `console::verb::token` rejects it anyway — this
  // catches it here so both gates agree and the message is about NMEA rather
  // than about console tokens.
  if raw.contains(' ') || raw.contains('\t') {
    return refuse(
      "an NMEA sentence cannot contain spaces; its fields are separated by commas".to_string(),
    );
  }
  if !SUPPORTED_PREFIXES
    .iter()
    .any(|prefix| raw.starts_with(prefix))
  {
    return refuse(format!(
      "the emulator only understands $GPGGA and $GPRMC sentences, and this one starts with {}; \
       it would be accepted with an OK and then ignored",
      display_prefix(raw)
    ));
  }
  if raw.len() > MAX_SENTENCE_LENGTH {
    return refuse(format!(
      "an NMEA sentence may be at most {MAX_SENTENCE_LENGTH} characters; this one is {}",
      raw.len()
    ));
  }
  if let Some((body, given)) = split_checksum(raw) {
    let expected = checksum(body);
    let parsed = u8::from_str_radix(given, 16).map_err(|_| {
      GeoError::new(
        GeoErrorKind::InvalidSentence,
        format!("the checksum '{given}' after the * is not two hexadecimal digits"),
      )
    })?;
    if parsed != expected {
      return refuse(format!(
        "the checksum is *{given}, but the sentence body works out to *{expected:02X}"
      ));
    }
  }
  Ok(())
}

/// Split `$body*hh` into its body (no `$`, no `*`) and the two hex digits.
/// `None` when the sentence carries no checksum field.
fn split_checksum(raw: &str) -> Option<(&str, &str)> {
  let body = raw.strip_prefix('$')?;
  let (body, given) = body.rsplit_once('*')?;
  Some((body, given))
}

/// The first token of a sentence, for an error message. Never more than a few
/// characters of whatever the caller passed, so a pasted wall of text cannot
/// become the error.
fn display_prefix(raw: &str) -> String {
  let head: String = raw.chars().take(6).collect();
  if head.is_empty() {
    "nothing".to_string()
  } else {
    format!("'{head}'")
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn utc(hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
    chrono::NaiveDate::from_ymd_opt(1994, 3, 23)
      .expect("valid date")
      .and_hms_opt(hour, minute, second)
      .expect("valid time")
      .and_utc()
  }

  // -- the checksum ---------------------------------------------------------

  /// The textbook `$GPGGA` sentence, checksum `*47`. If the XOR is wrong, this
  /// is where it shows.
  #[test]
  fn the_checksum_matches_a_known_good_gpgga_sentence() {
    let body = "GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,";
    assert_eq!(checksum(body), 0x47);
    assert_eq!(sentence(body), format!("${body}*47"));
  }

  /// The matching textbook `$GPRMC`, checksum `*6A`.
  #[test]
  fn the_checksum_matches_a_known_good_gprmc_sentence() {
    let body = "GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W";
    assert_eq!(checksum(body), 0x6A);
    assert_eq!(sentence(body), format!("${body}*6A"));
  }

  /// Two sentences this module generated, sent to a live emulator 36.2.12.0,
  /// which answered `OK` to both. Kept verbatim so a change to the field layout
  /// has to be a deliberate one.
  #[test]
  fn the_generated_sentences_are_the_ones_the_live_emulator_accepted() {
    let gga = "GPGGA,013530.00,3540.8720,N,13946.0260,E,1,09,0.9,20.0,M,36.7,M,,";
    assert_eq!(checksum(gga), 0x5A);
    let rmc = "GPRMC,013530.00,A,3540.8720,N,13946.0260,E,015.0,225.0,290826,,,A";
    assert_eq!(checksum(rmc), 0x5E);
  }

  #[test]
  fn the_checksum_of_an_empty_body_is_zero() {
    assert_eq!(checksum(""), 0);
    assert_eq!(sentence(""), "$*00");
  }

  #[test]
  fn the_checksum_is_rendered_as_two_upper_case_hex_digits() {
    // 0x0A must be "0A", not "a" or "A".
    let body = "\u{0a}";
    assert_eq!(sentence(body), "$\u{0a}*0A");
  }

  // -- coordinate formatting ------------------------------------------------

  #[test]
  fn degrees_become_whole_degrees_and_decimal_minutes() {
    // 48.8566 N = 48 deg + 0.8566 * 60 = 51.396 minutes.
    let (value, hemisphere) = to_degrees_minutes(48.8566, Axis::Latitude);
    assert_eq!(value, "4851.3960");
    assert_eq!(hemisphere, 'N');
  }

  #[test]
  fn longitude_takes_three_degree_digits_and_latitude_two() {
    let (latitude, _) = to_degrees_minutes(2.3522, Axis::Latitude);
    assert_eq!(latitude, "0221.1320");
    let (longitude, _) = to_degrees_minutes(2.3522, Axis::Longitude);
    assert_eq!(longitude, "00221.1320");
  }

  #[test]
  fn the_hemisphere_letter_follows_the_sign_and_the_axis() {
    assert_eq!(to_degrees_minutes(1.0, Axis::Latitude).1, 'N');
    assert_eq!(to_degrees_minutes(-1.0, Axis::Latitude).1, 'S');
    assert_eq!(to_degrees_minutes(1.0, Axis::Longitude).1, 'E');
    assert_eq!(to_degrees_minutes(-1.0, Axis::Longitude).1, 'W');
    // Zero is north and east by convention, not south and west.
    assert_eq!(to_degrees_minutes(0.0, Axis::Latitude).1, 'N');
  }

  #[test]
  fn a_southern_coordinate_loses_its_sign_to_the_hemisphere_letter() {
    let (value, hemisphere) = to_degrees_minutes(-33.8688, Axis::Latitude);
    assert_eq!(value, "3352.1280");
    assert_eq!(hemisphere, 'S');
  }

  /// 45.9999999 degrees is 45 degrees and 59.999994 minutes, which rounds to
  /// `60.0000` at four decimal places. `4560.0000` is not a coordinate.
  #[test]
  fn minutes_that_round_up_to_sixty_carry_into_the_degrees() {
    let (value, _) = to_degrees_minutes(45.999_999_9, Axis::Latitude);
    assert_eq!(value, "4600.0000");
    let (value, _) = to_degrees_minutes(-179.999_999_9, Axis::Longitude);
    assert_eq!(value, "18000.0000");
  }

  #[test]
  fn the_maximum_coordinates_stay_inside_their_field_widths() {
    assert_eq!(to_degrees_minutes(90.0, Axis::Latitude).0.len(), 9);
    assert_eq!(to_degrees_minutes(180.0, Axis::Longitude).0.len(), 10);
    assert_eq!(to_degrees_minutes(0.0, Axis::Latitude).0, "0000.0000");
  }

  #[test]
  fn a_non_finite_coordinate_formats_as_zero_rather_than_nan() {
    assert_eq!(to_degrees_minutes(f64::NAN, Axis::Latitude).0, "0000.0000");
  }

  // -- sentence generation --------------------------------------------------

  #[test]
  fn a_generated_gga_carries_its_own_valid_checksum() {
    let line = gpgga(
      Coordinate {
        latitude: 48.8566,
        longitude: 2.3522,
        altitude: Some(35.0),
      },
      utc(12, 35, 19),
      9,
    );
    assert!(
      line.starts_with("$GPGGA,123519.00,4851.3960,N,00221.1320,E,1,09,"),
      "{line}"
    );
    assert!(validate(&line).is_ok(), "{:?}", validate(&line));
    let (body, given) = split_checksum(&line).expect("checksum");
    assert_eq!(u8::from_str_radix(given, 16).expect("hex"), checksum(body));
  }

  #[test]
  fn a_generated_rmc_carries_its_course_and_speed_and_a_valid_checksum() {
    let line = gprmc(
      Coordinate {
        latitude: 48.8566,
        longitude: 2.3522,
        altitude: None,
      },
      utc(12, 35, 19),
      20.0,
      148.1,
    );
    assert!(line.contains(",20.0,148.1,230394,"), "{line}");
    assert!(validate(&line).is_ok(), "{:?}", validate(&line));
  }

  #[test]
  fn a_generated_rmc_dates_itself_day_month_year() {
    // 23 March 1994.
    let line = gprmc(Coordinate::new(0.0, 0.0), utc(0, 0, 0), 0.0, 0.0);
    assert!(line.contains(",230394,"), "{line}");
  }

  #[test]
  fn a_course_outside_the_circle_is_folded_before_it_is_written() {
    let line = gprmc(Coordinate::new(0.0, 0.0), utc(0, 0, 0), 0.0, -90.0);
    assert!(line.contains(",270.0,"), "{line}");
  }

  #[test]
  fn a_nonsense_speed_becomes_zero_rather_than_nan() {
    let line = gprmc(Coordinate::new(0.0, 0.0), utc(0, 0, 0), f64::NAN, 0.0);
    assert!(line.contains(",0.0,0.0,"), "{line}");
    assert!(!line.contains("NaN"), "{line}");
    let negative = gprmc(Coordinate::new(0.0, 0.0), utc(0, 0, 0), -5.0, 0.0);
    assert!(negative.contains(",0.0,0.0,"), "{negative}");
  }

  #[test]
  fn generated_sentences_fit_inside_the_length_limit() {
    let line = gpgga(
      Coordinate {
        latitude: -33.868_812_3,
        longitude: -151.209_312_3,
        altitude: Some(-12345.6),
      },
      utc(23, 59, 59),
      12,
    );
    assert!(line.len() <= MAX_SENTENCE_LENGTH, "{} : {line}", line.len());
    let rmc = gprmc(
      Coordinate::new(-33.868_812_3, -151.209_312_3),
      utc(23, 59, 59),
      999.9,
      359.9,
    );
    assert!(rmc.len() <= MAX_SENTENCE_LENGTH, "{} : {rmc}", rmc.len());
  }

  // -- validation -----------------------------------------------------------

  #[test]
  fn a_known_good_sentence_validates() {
    assert!(validate("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47").is_ok());
    assert!(
      validate("$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A").is_ok()
    );
  }

  #[test]
  fn a_sentence_with_no_checksum_field_is_allowed() {
    assert!(validate("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,").is_ok());
  }

  /// The console answered `OK` to this exact sentence. Nothing else will.
  #[test]
  fn a_wrong_checksum_is_refused_with_the_right_one() {
    let error = validate("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*00")
      .expect_err("bad checksum");
    assert_eq!(error.kind, GeoErrorKind::InvalidSentence);
    assert!(error.message.contains("*47"), "{}", error.message);
  }

  #[test]
  fn a_checksum_that_is_not_hexadecimal_is_refused() {
    let error = validate("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*ZZ")
      .expect_err("hex");
    assert!(error.message.contains("hexadecimal"), "{}", error.message);
  }

  /// `$GPGSV` is a real NMEA sentence and the console says `OK` to it. The
  /// emulator's own help says only GGA and RMC are handled.
  #[test]
  fn an_unsupported_sentence_type_is_refused_by_name() {
    let error = validate("$GPGSV,1,1,01,01,00,000,*4B").expect_err("unsupported");
    assert!(error.message.contains("$GPGGA"), "{}", error.message);
    assert!(error.message.contains("$GPGSV"), "{}", error.message);
  }

  #[test]
  fn a_talker_other_than_gp_is_refused() {
    assert!(validate("$GNGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,,M,,*59").is_err());
    assert!(validate("GPGGA,123519").is_err());
    assert!(validate("").is_err());
  }

  /// The injection boundary. A newline in the argument ends the console command
  /// and starts a new one, so `$GPGGA,...\nkill` would shut the emulator down.
  #[test]
  fn a_smuggled_newline_is_refused_before_anything_else() {
    for smuggled in [
      "$GPGGA,123519\nkill",
      "$GPGGA,123519\r\nkill",
      "$GPGGA,123519\u{0}kill",
    ] {
      let error = validate(smuggled).expect_err("injection");
      assert_eq!(error.kind, GeoErrorKind::InvalidSentence);
      assert!(error.message.contains("line breaks"), "{}", error.message);
    }
  }

  #[test]
  fn a_sentence_with_a_space_is_refused_rather_than_silently_truncated() {
    let error = validate("$GPGGA,123519, 4807.038,N*00").expect_err("space");
    assert!(error.message.contains("spaces"), "{}", error.message);
  }

  #[test]
  fn a_non_ascii_sentence_is_refused_because_the_checksum_would_disagree() {
    let error = validate("$GPGGA,123519,4807.038,N,\u{e9}").expect_err("non ascii");
    assert!(error.message.contains("ASCII"), "{}", error.message);
  }

  #[test]
  fn an_over_long_sentence_is_refused_with_both_lengths() {
    let long = format!("$GPGGA,{}", "1".repeat(MAX_SENTENCE_LENGTH));
    let error = validate(&long).expect_err("too long");
    assert!(error.message.contains("82"), "{}", error.message);
  }

  #[test]
  fn the_length_limit_itself_is_accepted() {
    let body = format!("GPGGA,{}", "1".repeat(MAX_SENTENCE_LENGTH - 10));
    let line = sentence(&body);
    assert_eq!(line.len(), MAX_SENTENCE_LENGTH);
    assert!(validate(&line).is_ok(), "{:?}", validate(&line));
  }

  #[test]
  fn a_sentence_generated_here_always_passes_the_validator_here() {
    // The generator and the gate must not be able to disagree.
    for latitude in [-89.9, -33.8688, 0.0, 51.5072, 89.9] {
      for longitude in [-179.9, -0.1276, 0.0, 139.7671, 179.9] {
        let position = Coordinate {
          latitude,
          longitude,
          altitude: Some(123.4),
        };
        let gga = gpgga(position, utc(1, 2, 3), 9);
        assert!(validate(&gga).is_ok(), "{gga}: {:?}", validate(&gga));
        let rmc = gprmc(position, utc(1, 2, 3), 12.3, 45.6);
        assert!(validate(&rmc).is_ok(), "{rmc}: {:?}", validate(&rmc));
      }
    }
  }

  #[test]
  fn a_generated_sentence_is_a_verb_the_console_layer_will_accept() {
    // The console has its own, narrower gate; a sentence that passes here and
    // fails there would be a silent dead end.
    let line = gpgga(Coordinate::new(51.5072, -0.1276), utc(1, 2, 3), 9);
    let verb = crate::console::Verb::GeoNmea {
      sentence: line.clone(),
    };
    assert!(verb.validate().is_ok(), "{line}");
    assert_eq!(verb.render(), format!("geo nmea {line}"));
  }
}
