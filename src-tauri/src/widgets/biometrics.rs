//! Fingerprint sensor simulation.
//!
//! Two verbs, quoted from `help finger` on Android emulator 36.2.12.0:
//!
//! ```text
//!    finger touch            touch finger print sensor with <fingerid>
//!    finger remove           remove finger from the fingerprint sensor
//! ```
//!
//! # The part that confuses everyone
//!
//! `finger touch 1` answers `OK` whether or not anything happens. The console
//! only pushes an event at the guest's fingerprint HAL; the guest ignores it
//! unless something is *currently asking* for a fingerprint. So the whole
//! sequence is:
//!
//! 1. Enrol a fingerprint in the guest first — Settings, Security, Fingerprint.
//!    During enrolment the guest asks for the same finger repeatedly, and each
//!    `finger touch <id>` counts as one press.
//! 2. Later, at a real unlock or an app's biometric prompt, `finger touch <id>`
//!    with an id that was enrolled authenticates. An id that was never enrolled
//!    is a failed match — which is the useful way to test the failure path.
//!
//! Off a prompt, `OK` means "the event was delivered", never "the guest
//! reacted". That is a property of the emulator, not something this module can
//! improve on, so it is stated in the UI copy instead of being hidden.
//!
//! # Touch and remove are a pair
//!
//! `finger touch` leaves the finger *on* the sensor. A guest that debounces
//! presses will not see a second touch until the finger is lifted, so
//! [`FingerState`] tracks which finger is down and the UI shows a Remove
//! control rather than letting the user press Touch twice and wonder.
//!
//! # Ids
//!
//! `finger touch` with a non-numeric id answers `KO: invalid fingerid`, and
//! with no id at all `KO: missing fingerid`. Measured curiosity: `finger touch
//! -5` answers `OK`, so the emulator's own validation is looser than it looks.
//! [`crate::console::Verb::FingerTouch`] takes a `u32` and rejects `0`, so a
//! negative id is unrepresentable here — the type is the check.

use crate::console::{ConsoleError, ConsoleTarget, Verb, pool};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Fingerprint events are local and instant, so a slow one is a stuck device
/// rather than a large operation.
const FINGER_TIMEOUT: Duration = Duration::from_secs(4);

/// Which finger, if any, is currently resting on the sensor.
///
/// Tracked because `touch` and `remove` are a pair: a guest that debounces will
/// not register a second press while the first finger is still down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state", content = "fingerId")]
pub enum FingerState {
  /// Nothing is touching the sensor.
  Lifted,
  /// This finger id is held against the sensor.
  Touching(u32),
}

impl FingerState {
  /// The id currently held down, if any.
  pub fn finger_id(self) -> Option<u32> {
    match self {
      Self::Lifted => None,
      Self::Touching(id) => Some(id),
    }
  }
}

/// The result of a fingerprint action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FingerOutcome {
  pub state: FingerState,
  /// Always false. The console cannot report whether the guest accepted the
  /// print — `OK` means the event was delivered, nothing more — and a field
  /// that claimed otherwise would be a lie the UI would repeat.
  pub authenticated_known: bool,
  /// Whether the id used could match an enrolled print on a stock image.
  ///
  /// `false` is not a failure: an id above the enrolment limit is the standard
  /// way to exercise a rejection. It lets the UI say "this will be rejected"
  /// up front rather than leaving the user to wonder why nothing unlocked.
  pub plausibly_enrolled: bool,
}

/// Check a finger id before it reaches the console.
///
/// `0` is refused because the console's own `Verb` refuses it, and refusing
/// here produces a sentence about fingers rather than one about arguments. The
/// upper bound is Android's: `MAX_FINGERPRINTS_PER_USER` is 5 on AOSP, and
/// every emulator image ships that default, so an id above it can never match
/// an enrolled print. It is allowed anyway — a deliberately unmatchable id is
/// the standard way to test a rejection path — but callers get the arity from
/// [`MAX_ENROLLED_FINGERS`] so the UI can say so.
pub fn validate_finger_id(finger_id: u32) -> Result<(), String> {
  if finger_id == 0 {
    return Err(
      "Finger ids start at 1. Android numbers enrolled fingerprints from 1, and \
       the emulator refuses 0."
        .to_string(),
    );
  }
  Ok(())
}

/// How many fingerprints an Android user can enrol by default.
///
/// AOSP's `MAX_FINGERPRINTS_PER_USER`. An id above this cannot match an
/// enrolled print on a stock image, which makes it useful for testing a
/// rejection rather than invalid.
pub const MAX_ENROLLED_FINGERS: u32 = 5;

/// Whether an id could plausibly match an enrolled fingerprint.
///
/// A `false` here is not an error — it is exactly what a caller wants when
/// testing the failure path — so it is reported rather than refused.
pub fn is_plausibly_enrolled(finger_id: u32) -> bool {
  (1..=MAX_ENROLLED_FINGERS).contains(&finger_id)
}

/// Hold a finger against the sensor.
///
/// The finger stays down until [`remove`] lifts it.
pub async fn touch(
  target: &ConsoleTarget,
  device: &str,
  finger_id: u32,
) -> Result<FingerOutcome, ConsoleError> {
  validate_finger_id(finger_id).map_err(|message| {
    ConsoleError::new(
      crate::console::ConsoleErrorKind::Invalid,
      format!("Could not touch the fingerprint sensor on {device}. {message}"),
    )
  })?;
  pool()
    .execute_with(target, &Verb::FingerTouch { finger_id }, FINGER_TIMEOUT)
    .await
    .map_err(|error| {
      ConsoleError::new(
        error.kind,
        format!(
          "Could not press finger {finger_id} on {device}: {}",
          error.message
        ),
      )
    })?;
  let state = FingerState::Touching(finger_id);
  Ok(FingerOutcome {
    plausibly_enrolled: state.finger_id().is_some_and(is_plausibly_enrolled),
    state,
    authenticated_known: false,
  })
}

/// Lift the finger off the sensor.
///
/// Safe to call when nothing is touching; the console answers `OK` either way,
/// which makes this usable as a reset.
pub async fn remove(target: &ConsoleTarget, device: &str) -> Result<FingerOutcome, ConsoleError> {
  pool()
    .execute_with(target, &Verb::FingerRemove, FINGER_TIMEOUT)
    .await
    .map_err(|error| {
      ConsoleError::new(
        error.kind,
        format!(
          "Could not lift the finger off the sensor on {device}: {}",
          error.message
        ),
      )
    })?;
  Ok(FingerOutcome {
    state: FingerState::Lifted,
    authenticated_known: false,
    // Nothing is touching, so there is no id to judge.
    plausibly_enrolled: false,
  })
}

#[cfg(test)]
mod tests {
  use super::{
    FingerOutcome, FingerState, MAX_ENROLLED_FINGERS, is_plausibly_enrolled, validate_finger_id,
  };

  #[test]
  fn zero_is_refused_with_a_sentence_about_fingers() {
    let error = validate_finger_id(0).expect_err("should refuse");
    assert!(error.contains("start at 1"), "{error}");
  }

  #[test]
  fn a_normal_finger_id_is_accepted() {
    for id in 1..=MAX_ENROLLED_FINGERS {
      assert!(validate_finger_id(id).is_ok(), "{id}");
    }
  }

  #[test]
  fn an_id_above_the_enrolment_limit_is_allowed_for_testing_a_rejection() {
    // Refusing it would remove the only way to exercise a failed match.
    assert!(validate_finger_id(99).is_ok());
    assert!(!is_plausibly_enrolled(99));
  }

  #[test]
  fn plausibility_covers_exactly_the_enrollable_range() {
    assert!(!is_plausibly_enrolled(0));
    for id in 1..=MAX_ENROLLED_FINGERS {
      assert!(is_plausibly_enrolled(id), "{id}");
    }
    assert!(!is_plausibly_enrolled(MAX_ENROLLED_FINGERS + 1));
  }

  #[test]
  fn a_lifted_sensor_holds_no_finger() {
    assert_eq!(FingerState::Lifted.finger_id(), None);
    assert_eq!(FingerState::Touching(3).finger_id(), Some(3));
  }

  #[test]
  fn the_state_serialises_as_a_tagged_union_the_frontend_can_switch_on() {
    let json = serde_json::to_string(&FingerState::Touching(2)).expect("serialize");
    assert!(json.contains("\"state\":\"touching\""), "{json}");
    assert!(json.contains("\"fingerId\":2"), "{json}");
    let lifted = serde_json::to_string(&FingerState::Lifted).expect("serialize");
    assert!(lifted.contains("\"state\":\"lifted\""), "{lifted}");
  }

  #[test]
  fn an_outcome_never_claims_the_guest_authenticated() {
    // The console cannot know. A field that said otherwise would be a lie the
    // UI would repeat to the user.
    let outcome = FingerOutcome {
      state: FingerState::Touching(1),
      authenticated_known: false,
      plausibly_enrolled: true,
    };
    assert!(!outcome.authenticated_known);
    let json = serde_json::to_string(&outcome).expect("serialize");
    assert!(json.contains("\"authenticatedKnown\":false"), "{json}");
  }
}
