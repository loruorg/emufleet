//! Cellular simulation: registration, signal, calls, SMS and the device's own
//! number.
//!
//! # Verified against
//!
//! Android emulator **36.2.12.0**, live on `emulator-5554`. The sub-commands,
//! verbatim from `adb -s emulator-5554 emu help gsm`:
//!
//! ```text
//! gsm list             list current phone calls
//! gsm call             create inbound phone call
//! gsm busy             close waiting outbound call as busy
//! gsm hold             change the state of an outbound call to 'held'
//! gsm accept           change the state of an outbound call to 'active'
//! gsm cancel           disconnect an inbound or outbound phone call
//! gsm data             modify data connection state
//! gsm meter            modify mobile data meterness
//! gsm voice            modify voice connection state
//! gsm status           display GSM status
//! gsm signal           set sets the rssi and ber
//! gsm signal-profile   set the signal strength profile
//! ```
//!
//! # What can and cannot be read back
//!
//! This is the widget where the honest answer is "partly", and pretending
//! otherwise would put invented numbers in front of a user.
//!
//! - `gsm status` answers, and only ever answers, two lines:
//!   ```text
//!   gsm voice state: home
//!   gsm data state:  home
//!   ```
//!   Those two are genuinely read back. [`GsmRegistration`] carries them.
//! - **`gsm list` is dead on this build.** Measured: with a call actively
//!   ringing — `dumpsys telephony.registry` reporting `mCallState=1`,
//!   `mRingingCallState=5`, `mPreciseCallState=Ringing call state: 5` — the
//!   console answered the four bytes `OK\r\n` and nothing else. So there is no
//!   call-state read path, and this module does not claim one.
//! - There is no console read path for signal strength, meterness or the
//!   device's own number either. `gsm status` does not print them and no other
//!   verb reports them.
//!
//! So [`RadioState`] is deliberately split in two: [`RadioState::registration`]
//! is what the device said, and [`RadioState::requested`] is what this process
//! last asked for and never got confirmation of. The UI is expected to show
//! that difference rather than blend the two.
//!
//! # SMS: the escaping is the feature
//!
//! `sms send` is the only inbound-SMS path that works on this build, and it
//! has three traps that all silently destroy a message. See
//! [`encode_sms_text`], which exists because of them.

use super::key_value;
use crate::console::Verb;
use crate::console::verb::GsmState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The highest `gsm signal-profile` level. `KO: invalid signal strength - must
/// be 0..4`.
pub const MAX_SIGNAL_PROFILE: u8 = 4;
/// The highest real `gsm signal` RSSI. `KO: invalid RSSI - must be 0..31 or 99`.
pub const MAX_RSSI: u8 = 31;
/// The highest real `gsm signal` bit error rate. `KO: invalid BER - must be
/// 0..7 or 99`.
pub const MAX_BER: u8 = 7;
/// The value both `rssi` and `ber` use for "unknown".
pub const UNKNOWN_SIGNAL: u8 = 99;

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

/// The two states `gsm status` reports. Genuinely read back from the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GsmRegistration {
  pub voice: GsmState,
  pub data: GsmState,
}

/// Parse a `gsm status` reply.
///
/// Captured verbatim from a live emulator (note the two spaces after
/// `data state:`, which is the emulator's own column padding):
///
/// ```text
/// gsm voice state: home
/// gsm data state:  home
/// ```
pub fn parse_gsm_status(lines: &[String]) -> Result<GsmRegistration, String> {
  let mut voice = None;
  let mut data = None;
  for line in lines {
    let Some((key, value)) = key_value(line) else {
      continue;
    };
    match key.trim().to_ascii_lowercase().as_str() {
      "gsm voice state" => voice = Some(parse_gsm_state(value)?),
      "gsm data state" => data = Some(parse_gsm_state(value)?),
      _ => {}
    }
  }
  Ok(GsmRegistration {
    voice: voice.ok_or("the emulator's radio report had no voice state")?,
    data: data.ok_or("the emulator's radio report had no data state")?,
  })
}

/// Map a registration word back to its enum.
///
/// The vocabulary comes from `help gsm data`, verbatim:
///
/// ```text
///   unregistered    no network available
///   home            on local network, non-roaming
///   roaming         on roaming network
///   searching       searching networks
///   denied          emergency calls only
///   off             same as 'unregistered'
///   on              same as 'home'
/// ```
///
/// `off` and `on` are aliases the emulator accepts on the way in and never
/// prints on the way out — it normalises them — but they are mapped here so a
/// build that echoes them does not become an error.
fn parse_gsm_state(value: &str) -> Result<GsmState, String> {
  match value.trim().to_ascii_lowercase().as_str() {
    "unregistered" | "off" => Ok(GsmState::Unregistered),
    "home" | "on" => Ok(GsmState::Home),
    "roaming" => Ok(GsmState::Roaming),
    "searching" => Ok(GsmState::Searching),
    "denied" => Ok(GsmState::Denied),
    // Quote `value` rather than the lowercased copy, so the message can be
    // matched against the line the emulator actually printed.
    _ => Err(format!(
      "the emulator reported a network registration state this build does not recognise: '{value}'"
    )),
  }
}

// ---------------------------------------------------------------------------
// Signal
// ---------------------------------------------------------------------------

/// How to set the reported signal strength.
///
/// Both forms take effect on the guest's **next 15-second radio update**, not
/// immediately — the emulator's own help says so: `changes the reported
/// strength and error rate on next (15s) update`. A UI that re-reads straight
/// after setting will see nothing change, which is the device behaving
/// correctly rather than the command failing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SignalStrength {
  /// `gsm signal-profile <0-4>`: none, poor, moderate, good, great. The
  /// simple control, and the one a bar-count UI maps onto directly.
  Profile { level: u8 },
  /// `gsm signal <rssi> [<ber>]`: the raw 3GPP figures.
  ///
  /// `rssi` is 0-31 or [`UNKNOWN_SIGNAL`]; `ber` is 0-7 percent or
  /// [`UNKNOWN_SIGNAL`].
  Raw {
    rssi: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ber: Option<u8>,
  },
}

impl SignalStrength {
  /// Reject what the emulator would reject, naming the value and the range.
  pub fn validate(&self) -> Result<(), String> {
    match self {
      Self::Profile { level } => {
        if *level > MAX_SIGNAL_PROFILE {
          return Err(format!(
            "signal level must be between 0 and {MAX_SIGNAL_PROFILE}, not {level}"
          ));
        }
        Ok(())
      }
      Self::Raw { rssi, ber } => {
        if *rssi > MAX_RSSI && *rssi != UNKNOWN_SIGNAL {
          return Err(format!(
            "signal strength must be between 0 and {MAX_RSSI}, or {UNKNOWN_SIGNAL} for unknown, not {rssi}"
          ));
        }
        if let Some(ber) = ber
          && *ber > MAX_BER
          && *ber != UNKNOWN_SIGNAL
        {
          return Err(format!(
            "bit error rate must be between 0 and {MAX_BER} percent, or {UNKNOWN_SIGNAL} for unknown, not {ber}"
          ));
        }
        Ok(())
      }
    }
  }

  fn to_verb(self) -> Verb {
    match self {
      Self::Profile { level } => Verb::GsmSignalProfile { strength: level },
      Self::Raw { rssi, ber } => Verb::GsmSignal { rssi, ber },
    }
  }
}

// ---------------------------------------------------------------------------
// The requested radio state
// ---------------------------------------------------------------------------

/// A partial cellular change: only the fields a caller actually set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CellularRequest {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub voice: Option<GsmState>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub data: Option<GsmState>,
  /// `gsm meter on|off` — whether the guest treats mobile data as metered,
  /// which is what makes Android hold back background sync and large
  /// downloads. Not readable back from the console.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub metered: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub signal: Option<SignalStrength>,
}

impl CellularRequest {
  pub fn is_empty(&self) -> bool {
    self.voice.is_none() && self.data.is_none() && self.metered.is_none() && self.signal.is_none()
  }

  pub fn validate(&self) -> Result<(), String> {
    match &self.signal {
      Some(signal) => signal.validate(),
      None => Ok(()),
    }
  }

  /// The console commands for this change.
  ///
  /// Order: registration first, then meterness, then signal. A signal strength
  /// set while the radio is `unregistered` is not wrong, but it is reported to
  /// the guest by the same radio update that carries the registration, so
  /// setting registration first is what makes one update carry both.
  ///
  /// Pure: it builds commands and sends nothing.
  pub fn to_verbs(&self) -> Vec<Verb> {
    let mut verbs = Vec::new();
    if let Some(state) = self.voice {
      verbs.push(Verb::GsmVoice { state });
    }
    if let Some(state) = self.data {
      verbs.push(Verb::GsmData { state });
    }
    if let Some(on) = self.metered {
      verbs.push(Verb::GsmMeter { on });
    }
    if let Some(signal) = self.signal {
      verbs.push(signal.to_verb());
    }
    verbs
  }
}

/// What this process last asked a device's radio to be.
///
/// Not a cache of the device's state — the console cannot report any of these,
/// so this is a record of intent and is labelled as such all the way out to the
/// UI. A field is `None` until this process sets it, which is the honest
/// answer for "the guest booted with some value and never told us what".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestedRadio {
  pub metered: Option<bool>,
  pub signal: Option<SignalStrength>,
  pub phone_number: Option<String>,
}

/// A device's radio, with the confirmed and the merely-requested kept apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RadioState {
  /// Read from `gsm status`. This is what the device says.
  pub registration: GsmRegistration,
  /// Last asked for by this process, never confirmed by the device. See the
  /// module docs for why the console cannot confirm any of it.
  pub requested: RequestedRadio,
}

// ---------------------------------------------------------------------------
// The requested-state store
// ---------------------------------------------------------------------------

/// Per-instance record of what was last requested.
///
/// Keyed by `Device::instance_id`, never by AVD name, for the same reason the
/// console pool is: one AVD running twice must not read the other instance's
/// settings.
fn echo() -> &'static Mutex<HashMap<String, RequestedRadio>> {
  static ECHO: OnceLock<Mutex<HashMap<String, RequestedRadio>>> = OnceLock::new();
  ECHO.get_or_init(Mutex::default)
}

/// Read back what this process last asked for.
///
/// Takes and drops the lock synchronously. There is no `.await` in this
/// function and there must never be one, or a stalled device would block every
/// other device's read.
pub fn recall(instance_id: &str) -> RequestedRadio {
  echo()
    .lock()
    .map(|map| map.get(instance_id).cloned().unwrap_or_default())
    .unwrap_or_default()
}

/// Record a change. `edit` runs with the lock held, so it must not block.
pub fn remember(instance_id: &str, edit: impl FnOnce(&mut RequestedRadio)) {
  if let Ok(mut map) = echo().lock() {
    edit(map.entry(instance_id.to_string()).or_default());
  }
}

/// Drop a device's record. Called when a device stops: the guest's radio goes
/// back to whatever the image boots with, so a remembered value would be a
/// lie the moment it starts again.
pub fn forget(instance_id: &str) {
  if let Ok(mut map) = echo().lock() {
    map.remove(instance_id);
  }
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

/// What to do to an existing call.
///
/// `gsm call` (place) and `gsm cancel` (end) have their own commands because
/// they are the two a UI puts on buttons; these are the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CallAction {
  /// `gsm accept <number>` — move a waiting or held call to active.
  Accept,
  /// `gsm busy <number>` — close a waiting outbound call as busy.
  Busy,
  /// `gsm hold <number>` — move a waiting or active call to held.
  Hold,
}

impl CallAction {
  pub fn to_verb(self, number: String) -> Verb {
    match self {
      Self::Accept => Verb::GsmAccept { number },
      Self::Busy => Verb::GsmBusy { number },
      Self::Hold => Verb::GsmHold { number },
    }
  }
}

/// Check a number against the emulator's own rule for `gsm` and `phonenumber`.
///
/// Verbatim refusal from the device: `KO: bad phone number format, use digits,
/// # and + only`.
pub fn validate_phone_number(number: &str) -> Result<(), String> {
  let trimmed = number.trim();
  if trimmed.is_empty() {
    return Err("enter a phone number".to_string());
  }
  if let Some(bad) = trimmed
    .chars()
    .find(|c| !(c.is_ascii_digit() || *c == '#' || *c == '+'))
  {
    return Err(format!(
      "a phone number may only contain digits, '#' and '+', so '{bad}' cannot be used"
    ));
  }
  Ok(())
}

// ---------------------------------------------------------------------------
// SMS
// ---------------------------------------------------------------------------

/// Encode a message body for `sms send`.
///
/// This is the whole reason the SMS path is not a one-liner. Three separate
/// failures were reproduced on a live emulator 36.2.12.0, and each destroys a
/// message in a different way.
///
/// **1. A raw newline splits the console line and runs the rest as a command.**
/// Sending `A[<LF>]B` delivered the SMS `A[` and answered
/// `KO: unknown command, try 'help'` — half a message on the device and a
/// stray command attempt on the console. That is the injection the console's
/// own validator guards against, seen happening.
///
/// **2. Raw non-BMP text is corrupted.** Sending the UTF-8 bytes of
/// `astral: 🎉 𝕏 𐍈 end` delivered `astral: ⟨2 junk bytes⟩ 핏 ͈ end`: the party
/// popper became two bytes of nothing, and `𝕏` (U+1D54F) arrived as the Hangul
/// syllable `핏` (U+D55F). The characters are not dropped, they are turned into
/// different, valid, wrong ones — so nothing downstream can tell it happened.
///
/// **3. Only four escapes exist, and anything else is a hard refusal.**
/// The emulator prints its own rule when you get it wrong:
///
/// ```text
/// message must be utf8 and can use the following escapes:
///     \n      for a newline
///     \xNN    where NN are two hexadecimal numbers
///     \uNNNN  where NNNN are four hexadecimal numbers
///     \\     to send a '\' character
///
///     anything else is an error
/// KO: badly formatted text
/// ```
///
/// So `\t`, `\r` and a trailing lone `\` are all `KO: badly formatted text` —
/// which means a user's message containing a Windows path, `C:\path`, is
/// refused outright unless the backslash is doubled.
///
/// # What this function does about it
///
/// - `\` becomes `\\`, so a literal backslash survives instead of eating the
///   next character or failing the message.
/// - A newline becomes `\n`, which is delivered as a real line break — proved:
///   `sms send ... 'line1\nline2'` arrived with a `0x0A` in the body.
/// - Every other control character becomes `\uNNNN`.
/// - Every character above U+FFFF becomes its **UTF-16 surrogate pair** as two
///   `\uNNNN` escapes. Proved on the device: the body `astral \uD83C\uDF89
///   \uD835\uDD4F` arrived as `astral 🎉 𝕏`, both characters intact at four
///   UTF-8 bytes each, where the raw emoji had arrived corrupt.
/// - `\xNN` is never emitted. It inserts a **raw byte**, so `\xE9` produces
///   invalid UTF-8 and the message is accepted with `OK` and then silently
///   never delivered — measured, twice, with `\x00` and `\xE9`.
///
/// The output contains no control characters by construction, so it also
/// satisfies the console verb layer's injection check rather than fighting it.
pub fn encode_sms_text(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut utf16 = [0u16; 2];
  for ch in text.chars() {
    match ch {
      '\\' => out.push_str("\\\\"),
      '\n' => out.push_str("\\n"),
      // C0, C1 and DEL. All are in the BMP, so one escape each.
      c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
      // Anything outside the BMP. `encode_utf16` produces exactly the
      // surrogate pair the emulator's `\uNNNN` reader reassembles.
      c if (c as u32) > 0xFFFF => {
        for unit in c.encode_utf16(&mut utf16) {
          out.push_str(&format!("\\u{unit:04X}"));
        }
      }
      c => out.push(c),
    }
  }
  out
}

/// True when a message needs surrogate-pair escaping to survive.
///
/// Worth surfacing: a UI can tell a user that their emoji is being sent the
/// long way round, and a diagnostic can explain why the wire text is longer
/// than what they typed.
pub fn has_non_bmp(text: &str) -> bool {
  text.chars().any(|c| (c as u32) > 0xFFFF)
}

/// A message that was accepted for sending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmsSent {
  pub number: String,
  /// Exactly what went on the wire, after [`encode_sms_text`]. Shown in
  /// diagnostics so an escaped message is explainable rather than mysterious.
  pub encoded: String,
  /// Whether the body needed surrogate-pair escaping.
  pub escaped_non_bmp: bool,
}

/// Check an SMS sender.
///
/// **Looser than [`validate_phone_number`], deliberately.** The emulator does
/// not apply its `gsm call` number rule to `sms send`; measured on 36.2.12.0,
/// `sms send abc "hello"` answers `OK` and the message lands with
/// `address=abc`. Bank and 2FA messages arrive from names, not numbers, so
/// refusing an alphanumeric sender would block a real test case.
///
/// What still has to hold is that the sender survives as **one console
/// argument**: no whitespace (which would split it and shift the message) and
/// no control characters (which would break the line framing).
fn validate_sms_sender(sender: &str) -> Result<(), String> {
  let trimmed = sender.trim();
  if trimmed.is_empty() {
    return Err("enter a sender".to_string());
  }
  if let Some(bad) = trimmed
    .chars()
    .find(|c| c.is_whitespace() || c.is_control())
  {
    return Err(format!(
      "a sender must be a single word, so '{bad}' cannot be used"
    ));
  }
  Ok(())
}

/// Build the `sms send` verb for a message, escaping the body.
///
/// Returns the verb and the record of what was encoded, so a caller does not
/// have to re-derive it.
pub fn sms_verb(sender: &str, text: &str) -> Result<(Verb, SmsSent), String> {
  validate_sms_sender(sender)?;
  if text.is_empty() {
    return Err("write a message before sending it".to_string());
  }
  let encoded = encode_sms_text(text);
  let sender = sender.trim().to_string();
  Ok((
    Verb::SmsSend {
      sender: sender.clone(),
      message: encoded.clone(),
    },
    SmsSent {
      number: sender,
      encoded,
      escaped_non_bmp: has_non_bmp(text),
    },
  ))
}

#[cfg(test)]
mod tests {
  use super::{
    CallAction, CellularRequest, GsmRegistration, MAX_BER, MAX_RSSI, MAX_SIGNAL_PROFILE,
    RequestedRadio, SignalStrength, UNKNOWN_SIGNAL, encode_sms_text, forget, has_non_bmp,
    parse_gsm_status, recall, remember, sms_verb, validate_phone_number,
  };
  use crate::console::Verb;
  use crate::console::verb::GsmState;

  fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
  }

  // -- registration ---------------------------------------------------------

  /// Captured verbatim from `adb -s emulator-5554 emu gsm status` on a live
  /// Android emulator 36.2.12.0, including the padding after `data state:`.
  const LIVE_STATUS: &str = "gsm voice state: home\ngsm data state:  home\nOK";

  #[test]
  fn the_live_gsm_status_reply_parses() {
    assert_eq!(
      parse_gsm_status(&lines(LIVE_STATUS)).expect("parse"),
      GsmRegistration {
        voice: GsmState::Home,
        data: GsmState::Home,
      }
    );
  }

  /// Captured after `gsm voice roaming`, which is how the read-back path was
  /// confirmed to be live rather than an echo.
  #[test]
  fn a_changed_voice_state_reads_back() {
    assert_eq!(
      parse_gsm_status(&lines(
        "gsm voice state: roaming\ngsm data state:  home\nOK"
      ))
      .expect("parse"),
      GsmRegistration {
        voice: GsmState::Roaming,
        data: GsmState::Home,
      }
    );
  }

  #[test]
  fn every_documented_registration_word_parses() {
    for (word, expected) in [
      ("unregistered", GsmState::Unregistered),
      ("home", GsmState::Home),
      ("roaming", GsmState::Roaming),
      ("searching", GsmState::Searching),
      ("denied", GsmState::Denied),
      // The two aliases from `help gsm data`.
      ("off", GsmState::Unregistered),
      ("on", GsmState::Home),
    ] {
      let parsed = parse_gsm_status(&lines(&format!(
        "gsm voice state: {word}\ngsm data state:  home"
      )))
      .expect(word);
      assert_eq!(parsed.voice, expected, "{word}");
    }
  }

  #[test]
  fn a_missing_line_is_an_error_rather_than_a_default() {
    let error = parse_gsm_status(&lines("gsm voice state: home\nOK")).expect_err("partial");
    assert!(error.contains("data"), "{error}");
  }

  /// The error must quote the emulator's line as printed. Matching is
  /// case-insensitive, but the message is not: a reader comparing the error
  /// against the console log needs the two to be the same string.
  #[test]
  fn an_unknown_registration_word_is_quoted_in_the_case_the_emulator_used() {
    let error = parse_gsm_status(&lines("gsm voice state: Teleporting\ngsm data state: home"))
      .expect_err("unknown");
    assert!(error.contains("Teleporting"), "{error}");
  }

  // -- signal ---------------------------------------------------------------

  #[test]
  fn a_signal_profile_renders_and_validates_across_its_whole_range() {
    for level in 0..=MAX_SIGNAL_PROFILE {
      let signal = SignalStrength::Profile { level };
      assert!(signal.validate().is_ok(), "{level}");
      let verb = super::SignalStrength::to_verb(signal);
      assert_eq!(verb.render(), format!("gsm signal-profile {level}"));
      assert_eq!(verb.validate(), Ok(()));
    }
  }

  #[test]
  fn a_signal_profile_above_four_is_refused_naming_the_value() {
    let error = SignalStrength::Profile { level: 7 }
      .validate()
      .expect_err("7");
    assert!(error.contains('7') && error.contains('4'), "{error}");
  }

  #[test]
  fn raw_signal_accepts_the_documented_range_and_the_unknown_sentinel() {
    for rssi in [0, 1, MAX_RSSI, UNKNOWN_SIGNAL] {
      assert!(
        SignalStrength::Raw { rssi, ber: None }.validate().is_ok(),
        "rssi {rssi}"
      );
    }
    for ber in [0, MAX_BER, UNKNOWN_SIGNAL] {
      assert!(
        SignalStrength::Raw {
          rssi: 20,
          ber: Some(ber)
        }
        .validate()
        .is_ok(),
        "ber {ber}"
      );
    }
  }

  /// 32 is one past the top of the range and is not the unknown sentinel, so it
  /// must be refused; 99 must not be, even though it is far above 31.
  #[test]
  fn raw_signal_refuses_out_of_range_but_not_the_sentinel() {
    assert!(
      SignalStrength::Raw {
        rssi: 32,
        ber: None
      }
      .validate()
      .is_err()
    );
    assert!(
      SignalStrength::Raw {
        rssi: 98,
        ber: None
      }
      .validate()
      .is_err()
    );
    assert!(
      SignalStrength::Raw {
        rssi: UNKNOWN_SIGNAL,
        ber: None
      }
      .validate()
      .is_ok()
    );
    assert!(
      SignalStrength::Raw {
        rssi: 10,
        ber: Some(8)
      }
      .validate()
      .is_err()
    );
    assert!(
      SignalStrength::Raw {
        rssi: 10,
        ber: Some(UNKNOWN_SIGNAL)
      }
      .validate()
      .is_ok()
    );
  }

  #[test]
  fn raw_signal_renders_with_and_without_a_bit_error_rate() {
    assert_eq!(
      super::SignalStrength::to_verb(SignalStrength::Raw {
        rssi: 20,
        ber: None
      })
      .render(),
      "gsm signal 20"
    );
    assert_eq!(
      super::SignalStrength::to_verb(SignalStrength::Raw {
        rssi: 20,
        ber: Some(3)
      })
      .render(),
      "gsm signal 20 3"
    );
  }

  // -- the cellular request -------------------------------------------------

  #[test]
  fn a_request_sends_only_the_fields_it_carries() {
    let rendered: Vec<String> = CellularRequest {
      metered: Some(true),
      ..CellularRequest::default()
    }
    .to_verbs()
    .iter()
    .map(Verb::render)
    .collect();
    assert_eq!(rendered, vec!["gsm meter on"]);
  }

  #[test]
  fn a_full_request_renders_registration_then_meter_then_signal() {
    let rendered: Vec<String> = CellularRequest {
      voice: Some(GsmState::Roaming),
      data: Some(GsmState::Denied),
      metered: Some(false),
      signal: Some(SignalStrength::Profile { level: 2 }),
    }
    .to_verbs()
    .iter()
    .map(Verb::render)
    .collect();
    assert_eq!(
      rendered,
      vec![
        "gsm voice roaming",
        "gsm data denied",
        "gsm meter off",
        "gsm signal-profile 2",
      ]
    );
  }

  #[test]
  fn an_empty_request_sends_nothing() {
    assert!(CellularRequest::default().is_empty());
    assert!(CellularRequest::default().to_verbs().is_empty());
  }

  #[test]
  fn a_request_validates_its_signal() {
    assert!(
      CellularRequest {
        signal: Some(SignalStrength::Profile { level: 9 }),
        ..CellularRequest::default()
      }
      .validate()
      .is_err()
    );
    assert!(CellularRequest::default().validate().is_ok());
  }

  #[test]
  fn every_registration_state_renders_a_verb_the_console_accepts() {
    for state in [
      GsmState::Unregistered,
      GsmState::Home,
      GsmState::Roaming,
      GsmState::Searching,
      GsmState::Denied,
      GsmState::Off,
      GsmState::On,
    ] {
      for verb in (CellularRequest {
        voice: Some(state),
        data: Some(state),
        ..CellularRequest::default()
      })
      .to_verbs()
      {
        assert_eq!(verb.validate(), Ok(()), "{}", verb.render());
      }
    }
  }

  // -- calls ----------------------------------------------------------------

  #[test]
  fn every_call_action_renders_its_own_command() {
    for (action, expected) in [
      (CallAction::Accept, "gsm accept 5551234"),
      (CallAction::Busy, "gsm busy 5551234"),
      (CallAction::Hold, "gsm hold 5551234"),
    ] {
      let verb = action.to_verb("5551234".to_string());
      assert_eq!(verb.render(), expected);
      assert_eq!(verb.validate(), Ok(()));
    }
  }

  /// The emulator's own rule, quoted in the function's docs:
  /// `KO: bad phone number format, use digits, # and + only`.
  #[test]
  fn a_phone_number_may_only_hold_digits_hash_and_plus() {
    assert!(validate_phone_number("5551234").is_ok());
    assert!(validate_phone_number("+15551234567").is_ok());
    assert!(validate_phone_number("*#06#").is_err());
    assert!(validate_phone_number("#123").is_ok());
    assert!(validate_phone_number("555-1234").is_err());
    assert!(validate_phone_number("555 1234").is_err());
    assert!(validate_phone_number("").is_err());
    assert!(validate_phone_number("   ").is_err());
  }

  #[test]
  fn a_rejected_phone_number_names_the_character_that_broke_it() {
    let error = validate_phone_number("555-1234").expect_err("hyphen");
    assert!(error.contains('-'), "{error}");
  }

  // -- SMS escaping ---------------------------------------------------------

  /// Plain text goes through untouched: escaping must not tax the common case.
  #[test]
  fn plain_ascii_is_left_alone() {
    assert_eq!(
      encode_sms_text("Your code is 123456"),
      "Your code is 123456"
    );
  }

  /// BMP non-ASCII was measured arriving intact as raw UTF-8, so it stays raw.
  /// `äöü ЖЗИ 日本語 ← ✓ ★` round-tripped byte for byte on the device.
  #[test]
  fn bmp_non_ascii_is_left_as_utf8() {
    assert_eq!(encode_sms_text("café 日本語 ★"), "café 日本語 ★");
    assert!(!has_non_bmp("café 日本語 ★"));
  }

  /// The measured fix for trap 2. `\uD83C\uDF89` is exactly what was sent to the
  /// device and exactly what came back as a correct four-byte `🎉`, where the
  /// raw emoji came back corrupt.
  #[test]
  fn an_astral_character_becomes_its_utf16_surrogate_pair() {
    assert_eq!(encode_sms_text("party[🎉]"), "party[\\uD83C\\uDF89]");
    assert!(has_non_bmp("party[🎉]"));
  }

  /// A second astral character from a different plane, to prove the arithmetic
  /// rather than one memorised pair. U+1D54F MATHEMATICAL DOUBLE-STRUCK X.
  #[test]
  fn a_second_astral_plane_character_encodes_correctly() {
    assert_eq!(encode_sms_text("𝕏"), "\\uD835\\uDD4F");
  }

  /// The very top of Unicode, U+10FFFF, is the boundary case for the surrogate
  /// arithmetic.
  #[test]
  fn the_highest_code_point_encodes_correctly() {
    assert_eq!(encode_sms_text("\u{10FFFF}"), "\\uDBFF\\uDFFF");
  }

  /// The measured fix for trap 1. A raw newline in the argument split the
  /// console line on the device; as `\n` it is delivered as a real line break.
  #[test]
  fn a_newline_becomes_the_documented_escape() {
    assert_eq!(encode_sms_text("line1\nline2"), "line1\\nline2");
  }

  /// The measured fix for trap 3. `\t` and `\r` are NOT escapes the emulator
  /// accepts — both answer `KO: badly formatted text` — so they must go out as
  /// `\uNNNN`, which is an escape it does accept.
  #[test]
  fn tab_and_carriage_return_use_the_unicode_escape_not_a_letter_escape() {
    assert_eq!(encode_sms_text("a\tb"), "a\\u0009b");
    assert_eq!(encode_sms_text("a\rb"), "a\\u000Db");
    assert!(!encode_sms_text("a\tb").contains("\\t"));
    assert!(!encode_sms_text("a\rb").contains("\\r"));
  }

  /// A Windows path is the everyday message that trap 3 destroys. Undoubled,
  /// `C:\path` reaches the emulator as `\p`, which is `KO: badly formatted
  /// text` — the message simply fails to send.
  #[test]
  fn a_backslash_is_doubled_so_a_windows_path_survives() {
    assert_eq!(encode_sms_text(r"C:\path"), r"C:\\path");
    assert_eq!(encode_sms_text("\\"), "\\\\");
    // A trailing lone backslash is one of the two forms measured as
    // `KO: badly formatted text`; doubled, it is legal.
    assert_eq!(encode_sms_text("end\\"), "end\\\\");
  }

  /// A user who types the two characters `\` and `n` must get those two
  /// characters, not a line break they never asked for.
  #[test]
  fn a_typed_backslash_n_is_not_turned_into_a_newline() {
    assert_eq!(encode_sms_text("a\\nb"), "a\\\\nb");
  }

  /// `\xNN` inserts a raw byte and can produce invalid UTF-8, which the
  /// emulator accepts with `OK` and then never delivers. It must never be
  /// emitted, for any input.
  #[test]
  fn the_raw_byte_escape_is_never_emitted() {
    let hostile = "\u{0}\u{1}\u{7}\u{1b}\u{7f}\u{85}\u{9f}\tabc\r\n\\🎉é";
    let encoded = encode_sms_text(hostile);
    assert!(!encoded.contains("\\x"), "{encoded}");
  }

  /// The output is the injection guard's postcondition: whatever went in, no
  /// control character comes out, so the console line cannot be split.
  #[test]
  fn no_input_can_put_a_control_character_on_the_wire() {
    for hostile in [
      "hi\nkill",
      "hi\r\nquit",
      "\u{0}",
      "a\u{1b}[31mred",
      "\u{85}next line",
      "tab\there",
    ] {
      let encoded = encode_sms_text(hostile);
      assert!(
        !encoded.chars().any(char::is_control),
        "{hostile:?} encoded to {encoded:?}"
      );
      // And therefore the console's own validator accepts it.
      let verb = Verb::SmsSend {
        sender: "5551234".to_string(),
        message: encoded,
      };
      assert_eq!(verb.validate(), Ok(()), "{hostile:?}");
    }
  }

  /// The live injection, encoded. `A[<LF>]B` delivered `A[` and then answered
  /// `KO: unknown command, try 'help'` on the device; encoded it is one command.
  #[test]
  fn the_reproduced_injection_becomes_one_harmless_command() {
    let (verb, _) = sms_verb("5573003", "A[\n]B").expect("encode");
    assert_eq!(verb.render(), "sms send 5573003 A[\\n]B");
    assert_eq!(verb.render().lines().count(), 1);
  }

  #[test]
  fn an_empty_message_is_refused_before_the_console_sees_it() {
    let error = sms_verb("5551234", "").expect_err("empty");
    assert!(error.contains("message"), "{error}");
  }

  /// Measured: `sms send abc "hi"` answers OK and lands with `address=abc`, so
  /// the emulator does not apply its `gsm call` number rule here. Bank and 2FA
  /// messages arrive from names, and refusing them would block a real test
  /// case.
  #[test]
  fn an_alphanumeric_sender_is_accepted_because_the_emulator_accepts_it() {
    let (verb, sent) = sms_verb("MyBank", "your code is 123456").expect("sender id");
    assert_eq!(verb.render(), "sms send MyBank your code is 123456");
    assert_eq!(sent.number, "MyBank");
    assert_eq!(verb.validate(), Ok(()));
  }

  /// What still has to hold: the sender must survive as **one** console
  /// argument. A space would shift the message; a control character would break
  /// the line framing.
  #[test]
  fn a_sender_that_would_not_survive_as_one_argument_is_refused() {
    for hostile in ["My Bank", "bank\nkill", "bank\ttab", ""] {
      let error = sms_verb(hostile, "hi").expect_err("{hostile:?} must be refused");
      assert!(
        error.contains("sender"),
        "{hostile:?} gave an unhelpful error: {error}"
      );
    }
  }

  /// A call really is refused on the emulator's own rule
  /// (`KO: bad phone number format, use digits, # and + only`), so the strict
  /// check has to survive for every verb that is not `sms send`.
  #[test]
  fn a_call_still_uses_the_strict_number_rule() {
    let error = validate_phone_number("55x1234").expect_err("bad number");
    assert!(error.contains('x'), "{error}");
  }

  #[test]
  fn a_sent_record_reports_whether_the_body_needed_surrogate_escaping() {
    let (_, plain) = sms_verb("5551234", "hello").expect("plain");
    assert!(!plain.escaped_non_bmp);
    assert_eq!(plain.encoded, "hello");

    let (_, emoji) = sms_verb("5551234", "party 🎉").expect("emoji");
    assert!(emoji.escaped_non_bmp);
    assert_eq!(emoji.encoded, "party \\uD83C\\uDF89");
  }

  #[test]
  fn a_sender_is_trimmed_before_it_goes_on_the_wire() {
    let (verb, sent) = sms_verb("  5551234  ", "hi").expect("trim");
    assert_eq!(verb.render(), "sms send 5551234 hi");
    assert_eq!(sent.number, "5551234");
  }

  // -- the requested-state store -------------------------------------------

  #[test]
  fn a_requested_value_comes_back_for_its_own_instance_only() {
    let one = "widgets-test-radio-a#1";
    let two = "widgets-test-radio-b#1";
    forget(one);
    forget(two);

    remember(one, |state| state.metered = Some(true));
    remember(two, |state| state.metered = Some(false));

    assert_eq!(recall(one).metered, Some(true));
    assert_eq!(recall(two).metered, Some(false));

    forget(one);
    forget(two);
  }

  #[test]
  fn an_unknown_instance_reports_nothing_requested_rather_than_a_guess() {
    assert_eq!(
      recall("widgets-test-radio-never-seen#1"),
      RequestedRadio::default()
    );
  }

  #[test]
  fn forgetting_an_instance_clears_every_field() {
    let id = "widgets-test-radio-c#1";
    remember(id, |state| {
      state.metered = Some(true);
      state.phone_number = Some("5551234".to_string());
      state.signal = Some(SignalStrength::Profile { level: 3 });
    });
    assert!(recall(id).phone_number.is_some());
    forget(id);
    assert_eq!(recall(id), RequestedRadio::default());
  }

  #[test]
  fn remembering_one_field_leaves_the_others_alone() {
    let id = "widgets-test-radio-d#1";
    forget(id);
    remember(id, |state| state.metered = Some(true));
    remember(id, |state| {
      state.signal = Some(SignalStrength::Raw {
        rssi: 12,
        ber: None,
      })
    });
    let state = recall(id);
    assert_eq!(state.metered, Some(true));
    assert_eq!(
      state.signal,
      Some(SignalStrength::Raw {
        rssi: 12,
        ber: None
      })
    );
    forget(id);
  }
}
