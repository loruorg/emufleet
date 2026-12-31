//! The geometry of a device window: the screen of the device, and one strip of
//! buttons to its right. Pure, in physical pixels.
//!
//! The strip and the gap have a fixed size and the screen keeps its shape, so
//! one number, the width of the screen, gives the size of the window.

use serde::{Deserialize, Serialize};

/// The strip, the gap between it and the screen, and the transparent rim that
/// holds the resize edges, in logical pixels. The same as `--strip-*` in
/// `src/styles/device-window.css`.
const STRIP: f64 = 44.0;
const GAP: f64 = 8.0;
const RIM: f64 = 5.0;
/// The short side of the smallest screen, in logical pixels.
const MIN_SHORT: f64 = 160.0;
/// No window is smaller than this, whoever resizes it, in logical pixels.
pub const MIN_WINDOW: (f64, f64) = (MIN_SHORT + STRIP + GAP + 2.0 * RIM, MIN_SHORT + 2.0 * RIM);
/// A new window shows a screen this tall, in logical pixels.
const NEW_HEIGHT: f64 = 720.0;
/// And no wider than this, for a landscape screen.
const NEW_WIDTH_MAX: f64 = 960.0;
/// Between the main window and a new device window, in logical pixels.
const BESIDE: f64 = 16.0;
/// Each open device window moves the next new one by this much.
const CASCADE: f64 = 32.0;
/// Sizes and shapes this close are the same: a window has whole pixels.
const SAME_PX: f64 = 1.5;
const SAME_RATIO: f64 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
  pub x: f64,
  pub y: f64,
  pub width: f64,
  pub height: f64,
}

impl Rect {
  pub fn center(&self) -> (f64, f64) {
    (self.x + self.width / 2.0, self.y + self.height / 2.0)
  }

  fn right(&self) -> f64 {
    self.x + self.width
  }

  fn bottom(&self) -> f64 {
    self.y + self.height
  }

  fn around(center: (f64, f64), (width, height): (f64, f64)) -> Self {
    Self {
      x: (center.0 - width / 2.0).round(),
      y: (center.1 - height / 2.0).round(),
      width,
      height,
    }
  }

  fn within(&self, area: &Rect) -> bool {
    self.x >= area.x - SAME_PX
      && self.y >= area.y - SAME_PX
      && self.right() <= area.right() + SAME_PX
      && self.bottom() <= area.bottom() + SAME_PX
  }

  /// Moved so that it is inside `area`. Its top left corner wins when it is
  /// larger than the area.
  pub fn inside(self, area: &Rect) -> Self {
    Self {
      x: self.x.min(area.right() - self.width).max(area.x),
      y: self.y.min(area.bottom() - self.height).max(area.y),
      ..self
    }
  }

  pub fn same_size(&self, (width, height): (f64, f64)) -> bool {
    (self.width - width).abs() < SAME_PX && (self.height - height).abs() < SAME_PX
  }
}

pub fn same_ratio(a: f64, b: f64) -> bool {
  (a / b - 1.0).abs() < SAME_RATIO
}

/// The edge or corner that a drag holds, by compass direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum Edge {
  North,
  NorthEast,
  East,
  SouthEast,
  South,
  SouthWest,
  West,
  NorthWest,
}

/// A corner reaches this far, in logical pixels: the screen is cut there.
#[cfg(target_os = "linux")]
const CORNER: f64 = 12.0;

impl Edge {
  /// The edge or corner at a point of a window, in logical pixels.
  #[cfg(target_os = "linux")]
  pub fn at((x, y): (f64, f64), (width, height): (f64, f64)) -> Option<Self> {
    // -1 at the start of the side, 1 at its end, 0 between.
    let side = |at: f64, size: f64, reach: f64| {
      i8::from(at >= size - reach) - i8::from(at < reach && at < size - reach)
    };
    Some(match (side(x, width, CORNER), side(y, height, CORNER)) {
      (-1, -1) => Self::NorthWest,
      (1, -1) => Self::NorthEast,
      (-1, 1) => Self::SouthWest,
      (1, 1) => Self::SouthEast,
      _ => match (side(x, width, RIM), side(y, height, RIM)) {
        (-1, _) => Self::West,
        (1, _) => Self::East,
        (_, -1) => Self::North,
        (_, 1) => Self::South,
        _ => return None,
      },
    })
  }

  /// Which way the edge faces: -1 is left or up, 1 is right or down.
  fn faces(self) -> (f64, f64) {
    match self {
      Self::North => (0.0, -1.0),
      Self::NorthEast => (1.0, -1.0),
      Self::East => (1.0, 0.0),
      Self::SouthEast => (1.0, 1.0),
      Self::South => (0.0, 1.0),
      Self::SouthWest => (-1.0, 1.0),
      Self::West => (-1.0, 0.0),
      Self::NorthWest => (-1.0, -1.0),
    }
  }
}

/// Where a device window was and how large, kept between runs. The center and
/// the long side, so it also fits a device that starts the other way round.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
  /// The center of the window on the desktop, in physical pixels. `None`
  /// where the system does not tell it (Wayland).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub center: Option<(f64, f64)>,
  /// The long side of the screen, in logical pixels.
  pub long: f64,
}

/// The shape a window keeps: the screen's aspect and the room around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
  /// Width over height of the screen.
  pub ratio: f64,
  /// What the window adds to the screen, in physical pixels.
  pub around: (f64, f64),
  scale: f64,
}

impl Shape {
  /// `floats` is false on a desktop without transparency, where the window has
  /// no rim.
  pub fn new(ratio: f64, scale: f64, floats: bool) -> Self {
    let rim = if floats { 2.0 * RIM } else { 0.0 };
    Self {
      ratio,
      around: ((STRIP + GAP + rim) * scale, rim * scale),
      scale,
    }
  }

  /// The window for a screen of this width.
  fn window(&self, screen_width: f64) -> (f64, f64) {
    (
      (screen_width + self.around.0).round(),
      (screen_width / self.ratio + self.around.1).round(),
    )
  }

  /// The width of the largest screen that a window of this size shows.
  fn screen_width(&self, (width, height): (f64, f64)) -> f64 {
    (width - self.around.0).min((height - self.around.1) * self.ratio)
  }

  /// The width of a screen with this long side.
  fn width_of_long(&self, long: f64) -> f64 {
    long * self.ratio.min(1.0)
  }

  /// The smallest screen, as its width.
  fn min_width(&self) -> f64 {
    MIN_SHORT * self.scale * self.ratio.max(1.0)
  }

  /// A screen width that is large enough to use and fits the display.
  fn limited(&self, screen_width: f64, area: &Rect) -> f64 {
    screen_width
      .max(self.min_width())
      .min(self.screen_width((area.width, area.height)))
      .max(1.0)
  }

  /// The long side of the screen of a new window, in physical pixels.
  pub fn new_long(&self) -> f64 {
    let logical = if self.ratio <= 1.0 {
      NEW_HEIGHT
    } else {
      (NEW_HEIGHT * self.ratio).min(NEW_WIDTH_MAX)
    };
    logical * self.scale
  }

  /// The long side of the screen in a window of this size.
  pub fn long(&self, size: (f64, f64)) -> f64 {
    self.screen_width(size) / self.ratio.min(1.0)
  }

  /// A window around `center`, for a screen with this long side, inside the
  /// display.
  pub fn centered(&self, center: (f64, f64), long: f64, area: &Rect) -> Rect {
    let width = self.limited(self.width_of_long(long), area);
    Rect::around(center, self.window(width)).inside(area)
  }

  /// The window `now` with a screen of this long side in this shape, around
  /// the same center. Half a pixel is cut off on both ways, so a turn and the
  /// turn back end where they began.
  pub fn turned(&self, now: Rect, long: f64, area: &Rect) -> Rect {
    let (width, height) = self.window(self.limited(self.width_of_long(long), area));
    Rect {
      x: now.x + ((now.width - width) / 2.0).trunc(),
      y: now.y + ((now.height - height) / 2.0).trunc(),
      width,
      height,
    }
    .inside(area)
  }

  /// A window for a screen with this long side: to the right of the main
  /// window, else to its left, else in the middle. Each window that is open
  /// already moves it a little.
  pub fn beside(&self, main: Option<Rect>, open: usize, long: f64, area: &Rect) -> Rect {
    let size = self.window(self.limited(self.width_of_long(long), area));
    let gap = BESIDE * self.scale;
    let shift = CASCADE * self.scale * open as f64;
    let spot = main.and_then(|main| {
      let right = main.right() + gap;
      let left = main.x - gap - size.0;
      let x = if right + size.0 <= area.right() {
        right
      } else if left >= area.x {
        left
      } else {
        return None;
      };
      Some((x, main.y))
    });
    let middle = Rect::around(area.center(), size);
    let (x, y) = spot.unwrap_or((middle.x, middle.y));
    Rect {
      x: x + shift,
      y: y + shift,
      ..middle
    }
    .inside(area)
  }

  /// True when no bar is beside the screen, to the rounding of a pixel.
  fn holds(&self, window: Rect) -> bool {
    let over = window.width - self.around.0 - (window.height - self.around.1) * self.ratio;
    over.abs() <= self.ratio.max(1.0) + 0.5
  }

  /// The window after its user changed the size freely, from `before`. The
  /// side that changed gives the size, and the top left corner stays.
  pub fn settled(&self, now: Rect, before: (f64, f64), area: &Rect) -> Rect {
    if now.same_size(before) || self.holds(now) {
      return now;
    }
    let wider = (now.width - before.0).abs() >= SAME_PX;
    let taller = (now.height - before.1).abs() >= SAME_PX;
    let wanted = match (wider, taller) {
      (true, false) => now.width - self.around.0,
      (false, true) => (now.height - self.around.1) * self.ratio,
      _ => self.screen_width((now.width, now.height)),
    };
    let (width, height) = self.window(self.limited(wanted, area));
    let next = Rect {
      width,
      height,
      ..now
    };
    // A window that its user moved over the edge of the display stays there.
    if now.within(area) {
      next.inside(area)
    } else {
      next
    }
  }

  /// The window while `edge` is dragged by (`dx`, `dy`) from `start`. The
  /// opposite side stays where it is.
  pub fn dragged(&self, start: Rect, edge: Edge, (dx, dy): (f64, f64), area: &Rect) -> Rect {
    let (across, down) = edge.faces();
    let from = self.screen_width((start.width, start.height));
    let by_x = across * dx;
    let by_y = down * dy * self.ratio;
    let by = if by_x.abs() >= by_y.abs() { by_x } else { by_y };
    let (width, height) = self.window(self.limited(from + by, area));
    Rect {
      x: if across < 0.0 {
        start.right() - width
      } else {
        start.x
      },
      y: if down < 0.0 {
        start.bottom() - height
      } else {
        start.y
      },
      width,
      height,
    }
  }

  /// What to keep of a window. `known` is false where the system does not
  /// tell where a window is.
  pub fn place(&self, window: Rect, known: bool) -> Place {
    Place {
      center: known.then(|| window.center()),
      long: self.long((window.width, window.height)) / self.scale,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const DISPLAY: Rect = Rect {
    x: 0.0,
    y: 0.0,
    width: 1600.0,
    height: 1000.0,
  };
  const PHONE: f64 = 0.45;

  fn rect(x: f64, y: f64, (width, height): (f64, f64)) -> Rect {
    Rect {
      x,
      y,
      width,
      height,
    }
  }

  /// The window has the shape of its screen: no bar beside the picture.
  fn assert_shape(shape: &Shape, window: Rect) {
    let screen = (
      window.width - shape.around.0,
      window.height - shape.around.1,
    );
    assert!(
      (screen.0 - screen.1 * shape.ratio).abs() <= 1.0,
      "{window:?} has a screen of {screen:?} for {}",
      shape.ratio
    );
  }

  #[test]
  fn a_new_window_is_the_screen_the_gap_and_the_strip() {
    let shape = Shape::new(PHONE, 1.0, true);
    let window = shape.beside(None, 0, shape.new_long(), &DISPLAY);
    assert_eq!((window.width, window.height), (324.0 + 62.0, 720.0 + 10.0));
    assert_shape(&shape, window);

    let solid = Shape::new(PHONE, 1.0, false).beside(None, 0, 720.0, &DISPLAY);
    assert_eq!((solid.width, solid.height), (324.0 + 52.0, 720.0));

    let tablet = Shape::new(1.6, 2.0, true);
    let area = rect(0.0, 0.0, (3200.0, 2000.0));
    let window = tablet.beside(None, 0, tablet.new_long(), &area);
    assert_eq!(
      window.width,
      1920.0 + 124.0,
      "a landscape width has a limit"
    );
    assert_shape(&tablet, window);
  }

  #[test]
  fn a_new_window_opens_beside_the_main_one_and_inside_the_display() {
    let shape = Shape::new(PHONE, 1.0, true);
    let main = rect(100.0, 60.0, (430.0, 880.0));
    let window = shape.beside(Some(main), 0, 720.0, &DISPLAY);
    assert_eq!((window.x, window.y), (546.0, 60.0));

    let at_right = rect(1150.0, 60.0, (430.0, 880.0));
    let window = shape.beside(Some(at_right), 0, 720.0, &DISPLAY);
    assert_eq!(
      window.right(),
      1134.0,
      "no room at the right: the left side"
    );

    let second = shape.beside(Some(main), 1, 720.0, &DISPLAY);
    assert_eq!((second.x, second.y), (578.0, 92.0));

    let small = rect(0.0, 0.0, (700.0, 500.0));
    let window = shape.beside(Some(rect(150.0, 0.0, (430.0, 500.0))), 3, 720.0, &small);
    assert!(window.within(&small), "{window:?}");
    assert_shape(&shape, window);
  }

  #[test]
  fn a_turn_keeps_the_center_and_the_long_side() {
    let upright = Shape::new(PHONE, 1.0, true);
    let now = upright.centered((800.0, 500.0), 720.0, &DISPLAY);
    let level = Shape::new(1.0 / PHONE, 1.0, true);
    let turned = level.turned(now, upright.long((now.width, now.height)), &DISPLAY);
    assert_shape(&level, turned);
    assert_eq!(turned.width, 720.0 + 62.0);
    let (x, y) = turned.center();
    assert!((x - 800.0).abs() <= 1.0 && (y - 500.0).abs() <= 1.0);

    let back = upright.turned(
      turned,
      level.long((turned.width, turned.height)),
      &DISPLAY,
    );
    assert_eq!(back, now);
  }

  #[test]
  fn turns_do_not_move_the_window() {
    let upright = Shape::new(PHONE, 1.0, true);
    let level = Shape::new(1.0 / PHONE, 1.0, true);
    for long in 600..720 {
      let first = upright.centered((800.0, 500.0), f64::from(long), &DISPLAY);
      let mut now = first;
      for _ in 0..4 {
        now = level.turned(now, upright.long((now.width, now.height)), &DISPLAY);
        now = upright.turned(now, level.long((now.width, now.height)), &DISPLAY);
      }
      let moved = (now.x - first.x).abs().max((now.y - first.y).abs());
      assert!(moved <= 1.0, "{long}: {first:?} {now:?}");
    }
  }

  #[test]
  fn a_turn_at_the_side_of_the_display_stays_inside() {
    let level = Shape::new(1.0 / PHONE, 1.0, true);
    let turned = level.centered((1500.0, 960.0), 900.0, &DISPLAY);
    assert!(turned.within(&DISPLAY), "{turned:?}");
    assert_shape(&level, turned);

    let upright = Shape::new(PHONE, 1.0, true);
    let tall = upright.centered((800.0, 500.0), 5000.0, &DISPLAY);
    assert!(tall.within(&DISPLAY), "{tall:?}");
    assert_shape(&upright, tall);
  }

  #[test]
  fn a_free_resize_settles_on_the_shape() {
    let shape = Shape::new(PHONE, 1.0, true);
    let before = (386.0, 730.0);
    // One side changed: it gives the size, and the other follows.
    let wide = shape.settled(rect(100.0, 100.0, (440.0, 730.0)), before, &DISPLAY);
    assert_eq!((wide.width, wide.height), (440.0, 850.0));
    let short = shape.settled(rect(100.0, 100.0, (386.0, 550.0)), before, &DISPLAY);
    assert_eq!((short.width, short.height), (305.0, 550.0));
    // Both changed: the screen that fits stays as it is.
    let both = shape.settled(rect(100.0, 100.0, (900.0, 550.0)), before, &DISPLAY);
    assert_eq!((both.x, both.y, both.width), (100.0, 100.0, 305.0));
    // The far side was in the display, so it stays there.
    let low = shape.settled(rect(100.0, 260.0, (440.0, 730.0)), before, &DISPLAY);
    assert!(low.within(&DISPLAY), "{low:?}");
    for window in [wide, short, both, low] {
      assert_shape(&shape, window);
      let again = shape.settled(window, before, &DISPLAY);
      assert_eq!(again, window, "a window with the shape stays as it is");
    }
  }

  #[test]
  fn each_edge_drags_the_shape_and_holds_the_other_side() {
    let shape = Shape::new(PHONE, 1.0, true);
    let start = rect(500.0, 100.0, (386.0, 730.0));
    for (edge, by) in [
      (Edge::East, (45.0, 0.0)),
      (Edge::South, (0.0, 100.0)),
      (Edge::SouthEast, (45.0, 20.0)),
    ] {
      let window = shape.dragged(start, edge, by, &DISPLAY);
      assert_shape(&shape, window);
      assert_eq!((window.width, window.height), (431.0, 830.0), "{edge:?}");
      assert_eq!((window.x, window.y), (500.0, 100.0), "{edge:?}");
    }
    let window = shape.dragged(start, Edge::NorthWest, (45.0, 100.0), &DISPLAY);
    assert_shape(&shape, window);
    assert_eq!((window.right(), window.bottom()), (886.0, 830.0));
    assert_eq!(window.width, 341.0);
    let window = shape.dragged(start, Edge::NorthEast, (45.0, 0.0), &DISPLAY);
    assert_eq!((window.x, window.bottom()), (500.0, 830.0));
  }

  #[cfg(target_os = "linux")]
  #[test]
  fn the_edges_are_on_the_rim_and_in_the_cut_corners() {
    let at = |x, y| Edge::at((x, y), (386.0, 730.0));
    assert_eq!(at(2.0, 300.0), Some(Edge::West));
    assert_eq!(at(383.0, 300.0), Some(Edge::East));
    assert_eq!(at(200.0, 0.0), Some(Edge::North));
    assert_eq!(at(200.0, 729.0), Some(Edge::South));
    assert_eq!(at(8.0, 10.0), Some(Edge::NorthWest));
    assert_eq!(at(376.0, 720.0), Some(Edge::SouthEast));
    assert_eq!(at(376.0, 3.0), Some(Edge::NorthEast));
    assert_eq!(at(3.0, 725.0), Some(Edge::SouthWest));
    assert_eq!(at(6.0, 300.0), None, "the screen gets this press");
    assert_eq!(at(200.0, 724.0), None);
  }

  #[test]
  fn a_drag_stops_at_the_smallest_screen_and_at_the_display() {
    for ratio in [PHONE, 1.0 / PHONE] {
      let shape = Shape::new(ratio, 1.0, true);
      let start = shape.centered((800.0, 500.0), 720.0, &DISPLAY);
      let least = shape.dragged(start, Edge::SouthEast, (-5000.0, -5000.0), &DISPLAY);
      assert_eq!(
        (least.width - 62.0).min(least.height - 10.0),
        MIN_SHORT,
        "the short side of the screen"
      );
      let most = shape.dragged(start, Edge::SouthEast, (5000.0, 5000.0), &DISPLAY);
      assert!(most.width <= DISPLAY.width && most.height <= DISPLAY.height);
      assert_shape(&shape, most);
    }
  }

  #[test]
  fn a_place_brings_the_window_back() {
    let shape = Shape::new(PHONE, 2.0, true);
    let area = rect(0.0, 0.0, (3200.0, 2000.0));
    let window = shape.centered((900.0, 800.0), 1100.0, &area);
    let place = shape.place(window, true);
    let center = place.center.expect("center");
    let again = shape.centered(center, place.long * 2.0, &area);
    assert!(again.same_size((window.width, window.height)));
    assert!((again.x - window.x).abs() <= 1.0 && (again.y - window.y).abs() <= 1.0);

    let unplaced = shape.place(window, false);
    assert_eq!((unplaced.center, unplaced.long), (None, place.long));
  }
}
