"use client";

/**
 * A theme switch that spreads from where it was asked for.
 *
 * The new theme is drawn as a circle that grows from the control's centre
 * until it covers the window, with the View Transitions API: the browser
 * snapshots the old theme, the class flips, and only the new snapshot's clip
 * animates. Where the API is missing, or motion is reduced, the switch is
 * instant. Either way the theme is applied by the time the call returns.
 */

export type ThemeChoice = "light" | "dark" | "system";

export interface RevealOrigin {
  x: number;
  y: number;
}

type StartViewTransition = (update: () => void) => {
  ready: Promise<void>;
  finished: Promise<void>;
};

/** 420ms, the top of the house range, on the house exponential ease-out. */
const DURATION_MS = 420;
const EASE = "cubic-bezier(0.16, 1, 0.3, 1)";

/** The centre of an element, in viewport coordinates. */
export function originOf(element: Element | null): RevealOrigin | null {
  if (!element) return null;
  const rect = element.getBoundingClientRect();
  return { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
}

function resolve(choice: ThemeChoice): "light" | "dark" {
  if (choice !== "system") return choice;
  return window.matchMedia("(prefers-color-scheme: dark)").matches
    ? "dark"
    : "light";
}

/**
 * Apply `next`, revealing it from `origin` when that is possible.
 *
 * `setTheme` is next-themes' setter: it stores the choice and keeps the class
 * in step afterwards. The class is flipped here as well, inside the
 * transition's update, so the snapshot of the new state is taken with the new
 * theme already painted.
 */
export function switchTheme(
  next: ThemeChoice,
  setTheme: (theme: string) => void,
  origin?: RevealOrigin | null,
): void {
  const root = document.documentElement;
  const target = resolve(next);
  const current = root.classList.contains("dark") ? "dark" : "light";
  const start = (
    document as Document & { startViewTransition?: StartViewTransition }
  ).startViewTransition;

  if (
    target === current ||
    root.dataset.motion === "reduced" ||
    typeof start !== "function"
  ) {
    setTheme(next);
    return;
  }

  const width = window.innerWidth;
  const height = window.innerHeight;
  const x = origin?.x ?? width - 24;
  const y = origin?.y ?? 22;
  const radius = Math.hypot(Math.max(x, width - x), Math.max(y, height - y));

  // Holds every CSS transition still while the snapshots are live, so the
  // new theme is not seen fading in underneath the circle.
  root.dataset.themeReveal = "";

  let transition: ReturnType<StartViewTransition>;
  try {
    transition = start.call(document, () => {
      root.classList.remove("light", "dark");
      root.classList.add(target);
      root.style.colorScheme = target;
      setTheme(next);
    });
  } catch {
    delete root.dataset.themeReveal;
    setTheme(next);
    return;
  }

  transition.ready
    .then(() => {
      root.animate(
        {
          clipPath: [
            `circle(0px at ${x}px ${y}px)`,
            `circle(${radius}px at ${x}px ${y}px)`,
          ],
        },
        {
          duration: DURATION_MS,
          easing: EASE,
          pseudoElement: "::view-transition-new(root)",
        },
      );
    })
    .catch(() => {
      // A skipped transition still ran its update: the theme is applied.
    });

  const settle = () => {
    delete root.dataset.themeReveal;
  };
  transition.finished.then(settle, settle);
}
