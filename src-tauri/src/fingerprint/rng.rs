//! A tiny deterministic PRNG used to synthesize per-device identifiers.
//!
//! We deliberately avoid the `rand` crate: the workspace forbids `unsafe` and
//! we want fully reproducible output from a seed so that a given emulated
//! device keeps a stable identity across runs (an emulator whose ANDROID_ID or
//! serial changes every boot is itself a fingerprinting tell). The seed is
//! derived from the device's UUID, so each EmuFleet device is unique but stable.
//!
//! Algorithm: SplitMix64 (public domain, by Sebastiano Vigna). Good enough for
//! non-cryptographic identifier generation; we are not protecting secrets here.

use sha2::{Digest, Sha256};

pub struct Rng {
  state: u64,
}

impl Rng {
  /// Seed the generator from an arbitrary string (e.g. a device UUID plus a
  /// domain tag). We hash the string so callers can pass human-readable seeds
  /// without worrying about distribution.
  pub fn from_seed(seed: &str) -> Self {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[0..8]);
    Self {
      state: u64::from_le_bytes(bytes),
    }
  }

  /// Next raw 64-bit value.
  pub fn next_u64(&mut self) -> u64 {
    // SplitMix64.
    self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = self.state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
  }

  /// Uniform integer in `[0, bound)`. `bound` must be > 0.
  pub fn below(&mut self, bound: u64) -> u64 {
    debug_assert!(bound > 0);
    self.next_u64() % bound
  }

  /// A lowercase hex string of exactly `len` hex digits.
  pub fn hex(&mut self, len: usize) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(len);
    for _ in 0..len {
      let nibble = (self.next_u64() & 0xF) as usize;
      s.push(DIGITS[nibble] as char);
    }
    s
  }

  /// A string of exactly `len` decimal digits. The first digit is guaranteed
  /// non-zero when `first_nonzero` is set (e.g. for serials that shouldn't be
  /// all-zeros).
  pub fn digits(&mut self, len: usize, first_nonzero: bool) -> String {
    let mut s = String::with_capacity(len);
    for i in 0..len {
      let d = if i == 0 && first_nonzero {
        1 + self.below(9)
      } else {
        self.below(10)
      };
      s.push((b'0' + d as u8) as char);
    }
    s
  }

  /// Pick one element from a non-empty slice.
  pub fn choice<'a, T>(&mut self, items: &'a [T]) -> &'a T {
    debug_assert!(!items.is_empty());
    &items[self.below(items.len() as u64) as usize]
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn same_seed_same_sequence() {
    let mut a = Rng::from_seed("device-abc");
    let mut b = Rng::from_seed("device-abc");
    for _ in 0..32 {
      assert_eq!(a.next_u64(), b.next_u64());
    }
  }

  #[test]
  fn different_seed_diverges() {
    let mut a = Rng::from_seed("device-abc");
    let mut b = Rng::from_seed("device-xyz");
    // Extremely unlikely to match on the first draw.
    assert_ne!(a.next_u64(), b.next_u64());
  }

  #[test]
  fn hex_has_expected_length_and_charset() {
    let mut r = Rng::from_seed("x");
    let h = r.hex(16);
    assert_eq!(h.len(), 16);
    assert!(
      h.chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
    );
  }

  #[test]
  fn digits_first_nonzero() {
    let mut r = Rng::from_seed("serial-seed");
    for _ in 0..50 {
      let d = r.digits(10, true);
      assert_eq!(d.len(), 10);
      assert_ne!(d.as_bytes()[0], b'0');
      assert!(d.chars().all(|c| c.is_ascii_digit()));
    }
  }

  #[test]
  fn below_is_in_range() {
    let mut r = Rng::from_seed("range");
    for _ in 0..1000 {
      assert!(r.below(7) < 7);
    }
  }
}
