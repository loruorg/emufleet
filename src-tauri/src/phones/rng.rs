//! Random values that are the same each time for one seed: SplitMix64. They
//! protect nothing, so they need not be secret.

use sha2::{Digest, Sha256};

#[derive(Debug)]
pub struct Rng {
  state: u64,
}

impl Rng {
  /// One seed gives other values for each `purpose`, so a new value in one
  /// place changes no other one.
  pub fn new(seed: &str, purpose: &str) -> Self {
    let digest = Sha256::digest(format!("{purpose}|{seed}"));
    let mut first = [0; 8];
    first.copy_from_slice(&digest[..8]);
    Self {
      state: u64::from_le_bytes(first),
    }
  }

  fn next(&mut self) -> u64 {
    self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = self.state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
  }

  /// A number from `low` up to, but not, `high`.
  pub fn between(&mut self, low: i64, high: i64) -> i64 {
    let span = u64::try_from(high - low).unwrap_or(1).max(1);
    low + i64::try_from(self.next() % span).unwrap_or_default()
  }

  /// A number from 0 to 1.
  pub fn share(&mut self) -> f64 {
    (self.next() >> 11) as f64 / (1u64 << 53) as f64
  }

  /// One of `items`, which has at least one.
  pub fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
    let index = self.between(0, i64::try_from(items.len()).unwrap_or(1));
    &items[usize::try_from(index).unwrap_or_default()]
  }

  /// `length` characters of `alphabet`.
  pub fn text(&mut self, alphabet: &str, length: usize) -> String {
    let all: Vec<char> = alphabet.chars().collect();
    (0..length).map(|_| *self.choose(&all)).collect()
  }

  pub fn digits(&mut self, length: usize) -> String {
    self.text("0123456789", length)
  }

  pub fn hex(&mut self, length: usize) -> String {
    self.text("0123456789abcdef", length)
  }

  /// Put a digit in the place of each `#`.
  pub fn fill(&mut self, pattern: &str) -> String {
    pattern
      .chars()
      .map(|c| match c {
        '#' => char::from(b'0' + u8::try_from(self.between(0, 10)).unwrap_or_default()),
        c => c,
      })
      .collect()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_seed_gives_the_same_values_and_each_purpose_others() {
    let hex = |seed, purpose| Rng::new(seed, purpose).hex(32);
    assert_eq!(hex("a", "serial"), hex("a", "serial"));
    assert_ne!(hex("a", "serial"), hex("b", "serial"));
    assert_ne!(hex("a", "serial"), hex("a", "imei"));
  }

  #[test]
  fn numbers_stay_in_their_limits() {
    let mut rng = Rng::new("a", "test");
    for _ in 0..500 {
      assert!((-3..4).contains(&rng.between(-3, 4)));
      assert!((0.0..1.0).contains(&rng.share()));
    }
    let filled = rng.fill("+49#7##");
    assert!(filled.starts_with("+49") && filled.len() == 7 && !filled.contains('#'));
  }
}
