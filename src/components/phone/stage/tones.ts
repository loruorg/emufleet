/**
 * The shades of the 3D stage, from the named ramp tokens in globals.css.
 *
 * WebGL and the 2D canvas cannot read a CSS variable, so the stage resolves
 * each token to a string one time per theme and hands the strings down.
 */

/** Reads one CSS custom property from the root element. */
function cssVar(name: string): string {
  return getComputedStyle(document.documentElement)
    .getPropertyValue(name)
    .trim();
}

/** The shades of one ramp that the stage uses. */
interface Ramp {
  ground: string;
  raised: string;
  sunken: string;
  track: string;
  ink: string;
  muted: string;
  stopped: string;
}

/**
 * The inks of the screen art. Lit glass is bright in both themes, so it uses
 * the paper ramp; boot and error art is dark in both themes, so it uses the
 * night ramp.
 */
export interface ArtTones {
  paper: Ramp;
  night: Ramp;
}

export interface StageTones {
  body: string;
  edge: string;
  /** Stopped glass. Black in both themes. */
  glass: string;
  cameraDot: string;
  gridMajor: string;
  gridMinor: string;
  ghost: string;
  sky: string;
  /** The ground colour of the hemisphere light. */
  bounce: string;
  /** The fog. It is the page ground, so the floor fades into the page. */
  fog: string;
  shadow: string;
  art: ArtTones;
}

function ramp(name: "paper" | "night", read: (name: string) => string): Ramp {
  const tone = (shade: keyof Ramp) => read(`--${name}-${shade}`);
  return {
    ground: tone("ground"),
    raised: tone("raised"),
    sunken: tone("sunken"),
    track: tone("track"),
    ink: tone("ink"),
    muted: tone("muted"),
    stopped: tone("stopped"),
  };
}

/** Every shade of the stage for one theme. `read` resolves a token. */
export function stageTones(
  dark: boolean,
  read: (name: string) => string = cssVar,
): StageTones {
  const paper = ramp("paper", read);
  const night = ramp("night", read);
  const theme = dark ? night : paper;
  return {
    body: theme.raised,
    edge: theme.stopped,
    glass: night.sunken,
    cameraDot: night.raised,
    gridMajor: theme.track,
    gridMinor: dark ? night.raised : paper.sunken,
    ghost: theme.muted,
    sky: read("--white"),
    bounce: dark ? night.raised : paper.track,
    fog: theme.ground,
    shadow: read("--black"),
    art: { paper, night },
  };
}
