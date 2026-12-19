//! What this emulator build's console actually understands.
//!
//! A feature that fires a verb an older emulator has never heard of gets back
//! `KO: unknown command, try 'help'`, which tells a user nothing. Asking the
//! console to enumerate itself once, and checking against that, lets a feature
//! grey itself out with a real explanation instead.
//!
//! Discovery is a single `help` per emulator build, cached for the session.
//! `help-verbose` prints the same table plus every subcommand's description; it
//! is an order of magnitude larger and adds nothing this needs, because the
//! command table dispatches on the **top-level** word and that is what `help`
//! lists. [`Verb::top_level`] is the other half of that contract, and a unit
//! test in `verb.rs` pins every variant's top-level word to the first word it
//! renders.
//!
//! # Its limit
//!
//! Discovery enumerates verbs, not argument *values*. `network speed 5g` is
//! accepted by 36.2.12.0 and rejected by older builds, and no amount of `help`
//! parsing reveals that — `network` is present either way. Value-level
//! compatibility has to come back as a `KO` and be reported as one.

use super::verb::Verb;
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

/// Where a capability set came from, so a caller can tell a real answer from a
/// fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CapabilitySource {
  /// Parsed from a live console's `help`.
  Discovered,
  /// `help` could not be reached or could not be parsed, so this is the set
  /// verified against the shipped binary at build time. Optimistic on purpose:
  /// refusing every feature because discovery failed would be worse than
  /// letting the emulator answer for itself.
  Assumed,
}

/// The console verbs one emulator build offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
  /// Top-level verb words, sorted. `BTreeSet` so the JSON the frontend caches
  /// is stable between runs.
  pub verbs: BTreeSet<String>,
  pub source: CapabilitySource,
}

/// The top-level verbs read out of the command table of the emulator this was
/// written against (36.2.12.0). Used when discovery is unavailable.
///
/// Deliberately only the verbs [`Verb`] can render, plus the two discovery
/// verbs: claiming support for something no typed verb reaches would be a lie
/// nobody could act on.
/// `cdma`, `icebox` and `physics` were missing from this list while
/// [`Verb::top_level`] rendered all three, so on the fallback path every one of
/// them was refused with "this emulator build has no 'physics' console
/// command" — a statement the shipped build contradicts. `adb -s emulator-5554
/// emu help` on 36.2.12.0 lists all three, and the `HELP` fixture in this
/// file's tests is that reply captured verbatim.
const ASSUMED_VERBS: &[&str] = &[
  "avd",
  "cdma",
  "event",
  "finger",
  "fold",
  "geo",
  "gsm",
  "help",
  "icebox",
  "network",
  "phonenumber",
  "physics",
  "ping",
  "posture",
  "power",
  "proxy",
  "redir",
  "rotate",
  "screenrecord",
  "sensor",
  "sms",
  "unfold",
  "wifi",
];

impl Capabilities {
  /// The fallback set, for when `help` could not be read.
  pub fn assumed() -> Self {
    Self {
      verbs: ASSUMED_VERBS
        .iter()
        .map(|verb| (*verb).to_string())
        .collect(),
      source: CapabilitySource::Assumed,
    }
  }

  /// Build a discovered set from the text of a `help` reply. Falls back to
  /// [`Self::assumed`] when the output parses to nothing recognisable, so an
  /// unexpected help format degrades to "assume it works" rather than
  /// "refuse everything".
  pub fn from_help(text: &str) -> Self {
    let verbs = parse_help(text);
    if verbs.is_empty() {
      return Self::assumed();
    }
    Self {
      verbs,
      source: CapabilitySource::Discovered,
    }
  }

  /// Whether this build can run the verb.
  pub fn supports(&self, verb: &Verb) -> bool {
    self.verbs.contains(verb.top_level())
  }

  /// Why a verb cannot run here, phrased for a user. `None` when it can.
  pub fn refusal(&self, verb: &Verb) -> Option<String> {
    if self.supports(verb) {
      return None;
    }
    Some(format!(
      "this emulator build has no '{}' console command",
      verb.top_level()
    ))
  }
}

/// Extract the top-level verb words from a `help` reply.
///
/// The real format, captured from emulator 36.2.12.0, is a bare list: an
/// unindented header, one four-space-indented **name and nothing else** per
/// command, a blank line, then two unindented footer lines.
///
/// ```text
/// Android console commands:
///     help|h|?
///     ping
///     geo
///     ...
///
/// Try 'help-verbose' for more description
/// Try 'help <command>' for command-specific help
/// ```
///
/// So the rule is: take indented lines, take the first word, and accept it when
/// it looks like a command name. `help|h|?` and `quit|exit` alias lists are
/// split on `|`; `?` is dropped because it is not a name any [`Verb`] renders.
///
/// Taking the *first* word rather than the whole line also handles a build that
/// prints a description column, without depending on one being there — an
/// earlier version of this parser required a description and would have
/// rejected every row of the output above, silently falling back to
/// [`Capabilities::assumed`] on every machine.
///
/// A stray indented word in some future format would be admitted as a verb.
/// That direction is the safe one: an extra name can only make the set more
/// permissive, and the worst case is the emulator answering `KO` exactly as it
/// would have before discovery existed. The reverse — dropping a real verb —
/// would disable a working feature, which is why nothing here is clever.
pub fn parse_help(text: &str) -> BTreeSet<String> {
  let mut verbs = BTreeSet::new();
  for line in text.lines() {
    // Prose lives at the left margin; the command list is indented.
    if !line.starts_with("  ") {
      continue;
    }
    let Some(first) = line.split_whitespace().next() else {
      continue;
    };
    for candidate in first.split('|') {
      if is_verb_name(candidate) {
        verbs.insert(candidate.to_string());
      }
    }
  }
  verbs
}

/// Whether a token from a help row can be a command name.
///
/// Lowercase, digits and `-` only, which is exactly the shape of every name in
/// the command table (`crash-on-exit`, `resize-display`, `signal-profile`), and
/// narrow enough that an indented prose word does not slip through. The length
/// bound is a sanity check, not a rule from the protocol.
fn is_verb_name(token: &str) -> bool {
  !token.is_empty()
    && token.len() <= 24
    && token
      .chars()
      .next()
      .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    && token
      .chars()
      .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Process-wide cache, keyed by a build identity the caller supplies.
///
/// Every device in a fleet runs the same managed SDK, so one `help` serves all
/// of them; the key exists so a future SDK swap does not serve a stale answer.
/// A `std::sync::Mutex` is safe here because nothing awaits while it is held —
/// the guard is taken, the map is read or written, and the guard is dropped,
/// all synchronously.
fn cache() -> &'static Mutex<std::collections::HashMap<String, Capabilities>> {
  static CACHE: OnceLock<Mutex<std::collections::HashMap<String, Capabilities>>> = OnceLock::new();
  CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// The cached capabilities for a build, if discovery has already run for it.
pub fn cached(build_key: &str) -> Option<Capabilities> {
  let guard = cache().lock().unwrap_or_else(|e| e.into_inner());
  guard.get(build_key).cloned()
}

/// Record a discovered set for a build. Only a `Discovered` set is stored: an
/// `Assumed` one is a fallback, and caching it would keep a transient failure
/// (a device still booting when `help` was first asked) alive for the session.
pub fn remember(build_key: &str, capabilities: &Capabilities) {
  if capabilities.source != CapabilitySource::Discovered {
    return;
  }
  let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
  guard.insert(build_key.to_string(), capabilities.clone());
}

#[cfg(test)]
pub(crate) fn clear_cache_for_tests() {
  let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
  guard.clear();
}

#[cfg(test)]
mod tests {
  use super::{
    Capabilities, CapabilitySource, cached, clear_cache_for_tests, parse_help, remember,
  };
  use crate::console::verb::Verb;

  /// The real `help` reply, captured verbatim from a running emulator
  /// 36.2.12.0 on 127.0.0.1:5554.
  ///
  /// Note what is **not** here: a description column, and `wifi`. Both are
  /// real. An earlier parser required a description and would have rejected
  /// every line of this, and `wifi add` on this very device answers
  /// `KO: unknown command, try 'help'` — which is the whole reason discovery
  /// exists rather than a hard-coded verb list.
  const HELP: &str = "Android console commands:
    help|h|?
    help-verbose
    ping
    automation
    event
    geo
    gsm
    cdma
    crash
    crash-on-exit
    kill
    restart
    network
    grpc
    power
    quit|exit
    redir
    sms
    avd
    qemu
    sensor
    physics
    finger
    debug
    rotate
    screenrecord
    fold
    unfold
    posture
    multidisplay
    icebox
    nodraw
    resize-display
    virtualscene-image
    proxy
    phonenumber

Try 'help-verbose' for more description
Try 'help <command>' for command-specific help
";

  /// A hypothetical build that adds a description column. Nothing observed
  /// prints this, but taking the first word costs nothing and survives it.
  const HELP_WITH_DESCRIPTIONS: &str = "Android console command help:

    help|h|?         print a list of commands
    geo              Geo-location commands
    resize-display   resize the display resolution to the preset size

try 'help <command>' for command-specific help
";

  #[test]
  fn the_real_help_yields_every_top_level_command_name() {
    let verbs = parse_help(HELP);
    for expected in [
      "help",
      "help-verbose",
      "ping",
      "avd",
      "geo",
      "gsm",
      "network",
      "power",
      "event",
      "sms",
      "sensor",
      "finger",
      "redir",
      "rotate",
      "screenrecord",
      "fold",
      "unfold",
      "posture",
      "proxy",
      "phonenumber",
    ] {
      assert!(verbs.contains(expected), "missing {expected} in {verbs:?}");
    }
  }

  /// The regression that only a real emulator exposed: every row of the real
  /// `help` is a bare name, so a parser that insisted on a description column
  /// found nothing and fell back to the assumed set on every machine, making
  /// discovery permanently dead.
  #[test]
  fn a_bare_name_row_with_no_description_is_still_a_command() {
    let verbs = parse_help("Android console commands:\n    ping\n    geo\n");
    assert!(verbs.contains("ping"));
    assert!(verbs.contains("geo"));
  }

  #[test]
  fn a_description_column_is_tolerated_even_though_nothing_prints_one() {
    let verbs = parse_help(HELP_WITH_DESCRIPTIONS);
    assert!(verbs.contains("geo"));
    assert!(verbs.contains("resize-display"));
    assert!(
      !verbs.contains("commands"),
      "the description text is not a command"
    );
  }

  #[test]
  fn hyphenated_command_names_survive() {
    let verbs = parse_help(HELP);
    assert!(verbs.contains("resize-display"));
    assert!(verbs.contains("crash-on-exit"));
    assert!(verbs.contains("virtualscene-image"));
  }

  #[test]
  fn an_alias_list_is_split_on_its_pipes() {
    let verbs = parse_help(HELP);
    assert!(verbs.contains("help"));
    assert!(verbs.contains("h"));
    assert!(verbs.contains("quit"));
    assert!(verbs.contains("exit"));
    assert!(
      !verbs.contains("?"),
      "'?' is not a name any typed verb renders to"
    );
  }

  #[test]
  fn the_prose_header_and_footer_are_not_mistaken_for_commands() {
    let verbs = parse_help(HELP);
    for prose in ["android", "console", "try", "for", "more", "description"] {
      assert!(!verbs.contains(prose), "'{prose}' is prose, not a command");
    }
  }

  /// The terminator is consumed as framing before this ever runs, but a caller
  /// that passes the whole transcript must not end up with an "ok" verb.
  #[test]
  fn a_terminator_left_in_the_text_is_not_a_command() {
    let verbs = parse_help(&format!("{HELP}OK\n"));
    assert!(!verbs.contains("ok"));
    assert!(!verbs.contains("OK"));
  }

  /// This emulator genuinely has no `wifi`, so the Wi-Fi verbs must read as
  /// unsupported rather than being fired and answered with `KO: unknown
  /// command`.
  #[test]
  fn a_verb_this_build_lacks_is_refused_by_name() {
    let capabilities = Capabilities::from_help(HELP);
    let verb = Verb::WifiAdd {
      ssid: "AndroidWifi".to_string(),
      password: None,
    };
    assert!(!capabilities.supports(&verb));
    let refusal = capabilities.refusal(&verb).expect("should refuse");
    assert!(refusal.contains("wifi"), "unhelpful message: {refusal}");
  }

  #[test]
  fn help_that_cannot_be_parsed_falls_back_to_the_assumed_set() {
    // Refusing every feature because a future emulator reformatted its help
    // would be a far worse failure than trying and being told KO.
    let capabilities = Capabilities::from_help("something entirely unexpected");
    assert_eq!(capabilities.source, CapabilitySource::Assumed);
    assert!(capabilities.supports(&Verb::Ping));
  }

  #[test]
  fn a_parsed_help_is_marked_as_discovered() {
    let capabilities = Capabilities::from_help(HELP);
    assert_eq!(capabilities.source, CapabilitySource::Discovered);
  }

  #[test]
  fn support_is_decided_on_the_top_level_word() {
    let capabilities = Capabilities::from_help(HELP);
    assert!(capabilities.supports(&Verb::SnapshotList), "avd is present");
    assert!(capabilities.supports(&Verb::Fold));
    assert!(capabilities.refusal(&Verb::Fold).is_none());
  }

  #[test]
  fn a_verb_dropped_from_the_list_is_refused_by_name() {
    // An emulator predating foldables has no `posture` row at all.
    let older = HELP.replace("    posture\n", "");
    assert_ne!(
      older, HELP,
      "the fixture no longer has the row being removed"
    );
    let capabilities = Capabilities::from_help(&older);
    let verb = Verb::SetPosture {
      posture: crate::console::verb::Posture::Opened,
    };
    assert!(!capabilities.supports(&verb));
    let refusal = capabilities.refusal(&verb).expect("should refuse");
    assert!(refusal.contains("posture"), "unhelpful message: {refusal}");
  }

  #[test]
  fn the_assumed_set_covers_every_verb_the_typed_surface_can_render() {
    // Otherwise a feature would be refused on the fallback path for a verb
    // this crate is perfectly able to send.
    let assumed = Capabilities::assumed();
    for verb in crate::console::verb::tests::sample_of_every_area() {
      assert!(
        assumed.supports(&verb),
        "the assumed set is missing '{}' for {verb:?}",
        verb.top_level()
      );
    }
  }

  /// The fallback set is used whenever `help` cannot be read — a device still
  /// booting, an unreadable console token, a timeout — and while `cdma`,
  /// `physics` and `icebox` were missing from it, every verb in those three
  /// areas came back as "this emulator build has no '<verb>' console command".
  /// The `HELP` fixture above is this very build's reply, and it lists all
  /// three, so that refusal was a false statement rather than a conservative
  /// one.
  #[test]
  fn the_fallback_set_does_not_refuse_verbs_this_build_actually_has() {
    let assumed = Capabilities::assumed();
    let discovered = Capabilities::from_help(HELP);
    for word in ["cdma", "physics", "icebox"] {
      assert!(
        discovered.verbs.contains(word),
        "the captured help no longer lists '{word}'"
      );
      assert!(
        assumed.verbs.contains(word),
        "the fallback set refuses '{word}', which this emulator build has"
      );
    }
  }

  #[test]
  fn only_a_discovered_set_is_cached() {
    clear_cache_for_tests();
    let key = "only-discovered-test";
    remember(key, &Capabilities::assumed());
    assert!(
      cached(key).is_none(),
      "a fallback must not become the session's answer"
    );

    let discovered = Capabilities::from_help(HELP);
    remember(key, &discovered);
    assert_eq!(cached(key), Some(discovered));
    clear_cache_for_tests();
  }
}
