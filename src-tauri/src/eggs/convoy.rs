//! `emufleet-mcp --convoy`: a convoy of phones crosses the terminal over three
//! layers of stars, the far ones slow and the near ones fast. It runs only
//! when stdout is a terminal, draws on the alternate screen, and puts the
//! screen and the cursor back when the convoy has passed or on Ctrl+C.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(50);
const PHONES: usize = 5;
const GAP: usize = 4;
/// Speed of the convoy, in columns per tick.
const SPEED: usize = 1;

const PHONE: [&str; 7] = [
  ".-----.", "| ::: |", "|.---.|", "||   ||", "|'---'|", "|  o  |", "'-----'",
];
const PHONE_W: usize = 7;
const PHONE_H: usize = 7;

/// Stars per layer for every 100 cells, and their speed in columns per tick.
const LAYERS: [(usize, usize, char); 3] = [(2, 1, '.'), (1, 2, '+'), (1, 3, '*')];

/// A small integer hash, stable across runs and platforms.
fn hash(a: usize, b: usize, c: usize) -> usize {
  let mut v = (a as u64)
    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
    .wrapping_add((b as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9))
    .wrapping_add((c as u64).wrapping_mul(0x94d0_49bb_1331_11eb));
  v ^= v >> 31;
  v = v.wrapping_mul(0xd6e8_feb8_6659_fd93);
  v ^= v >> 32;
  v as usize
}

/// The length of the convoy, nose to tail, in columns.
fn convoy_length() -> usize {
  PHONES * PHONE_W + (PHONES - 1) * GAP
}

/// Ticks until the last phone has left the screen.
pub fn ticks(width: usize) -> usize {
  (width + convoy_length() + 8) / SPEED
}

/// One frame, `height` lines of `width` characters joined by `\n`.
pub fn frame(width: usize, height: usize, tick: usize) -> String {
  let mut grid = vec![vec![' '; width]; height];
  if width == 0 || height == 0 {
    return grid
      .into_iter()
      .map(|row| row.into_iter().collect::<String>())
      .collect::<Vec<_>>()
      .join("\n");
  }
  for (layer, (density, speed, glyph)) in LAYERS.iter().enumerate() {
    let count = (width * height * density).div_ceil(100);
    for i in 0..count {
      let x0 = hash(layer, i, 1) % width;
      let y = hash(layer, i, 2) % height;
      // Stars stream right to left, so the convoy seems to fly forward.
      let x = (x0 + width * 64 - (tick * speed) % width) % width;
      grid[y][x] = *glyph;
    }
  }
  let lane = height.saturating_sub(PHONE_H) / 2;
  let head = (tick * SPEED) as isize - 1;
  for phone in 0..PHONES {
    let right = head - (phone * (PHONE_W + GAP)) as isize;
    let left = right - PHONE_W as isize + 1;
    // Each phone bobs on its own beat.
    let bob = ((tick as f32 * 0.25 + phone as f32 * 1.3).sin() * 1.2).round() as isize;
    let top = lane as isize + bob;
    for (row, line) in PHONE.iter().enumerate() {
      for (col, c) in line.chars().enumerate() {
        put(&mut grid, left + col as isize, top + row as isize, c);
      }
    }
    // Exhaust behind each phone, flickering.
    let flame = if (tick + phone).is_multiple_of(2) {
      "=-"
    } else {
      "~-"
    };
    for (k, c) in flame.chars().enumerate() {
      put(&mut grid, left - 1 - k as isize, top + 3, c);
    }
  }
  grid
    .into_iter()
    .map(|row| row.into_iter().collect::<String>())
    .collect::<Vec<_>>()
    .join("\n")
}

fn put(grid: &mut [Vec<char>], x: isize, y: isize, c: char) {
  if x < 0 || y < 0 {
    return;
  }
  if let Some(cell) = grid
    .get_mut(y as usize)
    .and_then(|row| row.get_mut(x as usize))
  {
    *cell = c;
  }
}

/// The terminal size, from `COLUMNS` and `LINES` when the shell exports them,
/// then from `stty`, then 80 x 24.
fn terminal_size() -> (usize, usize) {
  let read = |name: &str| {
    std::env::var(name)
      .ok()
      .and_then(|v| v.trim().parse::<usize>().ok())
  };
  if let (Some(cols), Some(rows)) = (read("COLUMNS"), read("LINES")) {
    return (cols, rows);
  }
  #[cfg(unix)]
  if let Some(size) = stty_size() {
    return size;
  }
  (80, 24)
}

#[cfg(unix)]
fn stty_size() -> Option<(usize, usize)> {
  let tty = std::fs::File::open("/dev/tty").ok()?;
  let output = std::process::Command::new("stty")
    .arg("size")
    .stdin(tty)
    .output()
    .ok()?;
  let text = String::from_utf8(output.stdout).ok()?;
  let mut parts = text.split_whitespace();
  let rows = parts.next()?.parse().ok()?;
  let cols = parts.next()?.parse().ok()?;
  Some((cols, rows))
}

/// Whether this terminal draws ANSI escapes. The classic Windows console
/// does not unless a program switches it on; Windows Terminal does.
fn ansi_terminal() -> bool {
  if cfg!(windows) {
    std::env::var_os("WT_SESSION").is_some() || std::env::var_os("TERM").is_some()
  } else {
    true
  }
}

const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[2J";
const LEAVE: &str = "\x1b[?25h\x1b[?1049l";
const HOME: &str = "\x1b[H";

async fn drive() {
  let (width, height) = terminal_size();
  let (width, height) = (width.clamp(20, 400), height.clamp(8, 200));
  let mut out = std::io::stdout();
  for tick in 0..=ticks(width) {
    let text = frame(width, height.saturating_sub(1), tick);
    if write!(out, "{HOME}{text}")
      .and_then(|()| out.flush())
      .is_err()
    {
      return;
    }
    tokio::time::sleep(TICK).await;
  }
}

/// Run the convoy. Exits 0 when it has passed or on Ctrl+C.
pub fn run() -> ExitCode {
  let mut out = std::io::stdout();
  if !out.is_terminal() || !ansi_terminal() {
    let _ = writeln!(out, "emufleet-mcp: the convoy runs only in a terminal.");
    return ExitCode::SUCCESS;
  }
  let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
  else {
    return ExitCode::SUCCESS;
  };
  let _ = write!(out, "{ENTER}");
  let _ = out.flush();
  runtime.block_on(async {
    tokio::select! {
      () = drive() => {}
      _ = tokio::signal::ctrl_c() => {}
    }
  });
  let _ = write!(out, "{LEAVE}");
  let _ = writeln!(out, "The convoy has passed.");
  let _ = out.flush();
  ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_frame_has_the_exact_size() {
    for (width, height) in [(80, 24), (20, 8), (133, 41), (0, 0), (5, 0)] {
      for tick in [0, 1, 17, 60, ticks(width)] {
        let text = frame(width, height, tick);
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines.len(), height.max(1), "{width}x{height}@{tick}");
        if height > 0 {
          for line in lines {
            assert_eq!(line.chars().count(), width, "{width}x{height}@{tick}");
          }
        }
      }
    }
  }

  #[test]
  fn the_convoy_crosses_and_leaves() {
    let has_phone = |tick| frame(80, 24, tick).contains(".-----.");
    assert!(!has_phone(0), "it starts off screen");
    assert!(has_phone(40), "it crosses");
    assert!(!has_phone(ticks(80)), "it has left");
  }

  #[test]
  fn frames_are_stable_and_the_stars_drift() {
    assert_eq!(frame(80, 24, 30), frame(80, 24, 30));
    assert_ne!(frame(80, 24, 0), frame(80, 24, 1));
  }
}
