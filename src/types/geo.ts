/**
 * GPS and route playback, mirroring `src-tauri/src/widgets/geo/`.
 *
 * # Latitude first here, longitude first on the wire
 *
 * Everything in this file is `{ latitude, longitude }`, the way a map API
 * hands it to you. The emulator console takes the opposite order:
 *
 * ```text
 * 'geo fix <longitude> <latitude> [<altitude> [<satellites> [<velocity>]]]'
 * ```
 *
 * That reversal happens in exactly one place in Rust
 * (`widgets::geo::fix_verb`) and nowhere in TypeScript. Do not reorder a
 * coordinate on this side; get it wrong and London lands in the Southern Ocean
 * with no error to show for it.
 *
 * # What actually reaches Android, measured on emulator 36.2.12.0
 *
 * ```text
 * $ adb -s emulator-5554 emu geo fix 139.7671 35.6812 20 9 15
 * OK
 * $ adb -s emulator-5554 shell dumpsys location
 *       last location=Location[gps 35.681198,139.767098 alt=20.0
 *         vel=7.71666 bear=0.0 ...]
 * ```
 *
 * - Position and altitude arrive.
 * - The velocity argument is **knots**: 15 kn came back as 7.71666 m/s.
 * - `bear=0.0`, always. `geo fix` has no bearing argument, so every
 *   `bearingDegrees` in this file is a **host-side value for the UI** — rotate
 *   a marker with it, never tell a user the device knows its heading.
 * - `geo nmea` is accepted (`OK`) and then dropped by this emulator build.
 *   `sendNmea` still exists; show `geo.nmea.notDelivered` beside it.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters.
 *
 * ```ts
 * const fix = await invoke<LastFix>("set_location", {
 *   request: { deviceId: device.id, latitude: 51.5072, longitude: -0.1276 },
 * });
 *
 * const status = await invoke<RouteStatus>("load_route", {
 *   request: { deviceId: device.id, path: chosenFile },
 * });
 * await invoke<RouteStatus>("play_route", { deviceId: device.id });
 *
 * const stop = await listen<RouteProgress>(EVENT_ROUTE_PROGRESS, (event) => {
 *   moveMarker(event.payload.latitude, event.payload.longitude);
 * });
 * ```
 *
 * A rejected call throws a {@link GeoError}, not a string.
 */

import type { ConsoleReply } from "./console";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/** What went wrong, in a form the UI can branch on. */
export type GeoErrorKind =
  /** A latitude, longitude, altitude or speed was out of range or not finite. */
  | "invalidCoordinate"
  /** A playback option, a sample index or a place name was out of range. */
  | "invalidOptions"
  /** The route file could not be opened or read. */
  | "unreadableFile"
  /** Not GPX, KML or KMZ, or not well-formed XML. */
  | "unsupportedFormat"
  /** The document parsed but held no usable points. */
  | "emptyRoute"
  /** The route holds more points, or would play for longer, than is allowed. */
  | "routeTooLong"
  /** No route has been loaded for this device yet. */
  | "noRouteLoaded"
  /** The route is not in a state that allows what was asked. */
  | "wrongState"
  /** The device is not running, or has no console port. */
  | "deviceUnreachable"
  /** The emulator console refused or never answered. */
  | "console"
  /** A supplied NMEA sentence was rejected before it was sent. */
  | "invalidSentence"
  /** The saved places file could not be written. */
  | "storage";

/**
 * A geo failure. `message` always names what was attempted and, where a device
 * is involved, which one; it is safe to show verbatim.
 */
export interface GeoError {
  kind: GeoErrorKind;
  message: string;
}

/** Whether a thrown value from a geo command is a structured error. */
export function isGeoError(value: unknown): value is GeoError {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = value as Partial<GeoError>;
  return (
    typeof candidate.kind === "string" && typeof candidate.message === "string"
  );
}

// ---------------------------------------------------------------------------
// Coordinates and fixes
// ---------------------------------------------------------------------------

/** A point on the sphere. Degrees, WGS 84; altitude in metres. */
export interface Coordinate {
  latitude: number;
  longitude: number;
  altitude: number | null;
}

/** One position to hand a device. */
export interface Fix {
  latitude: number;
  longitude: number;
  altitude: number | null;
  /** Satellites tracked, 1-12. */
  satellites: number | null;
  /** Ground speed in **knots**, which is the unit `geo fix` takes. */
  speedKnots: number | null;
}

/** Where a remembered fix came from. */
export type FixSource = "manual" | "route";

/**
 * The last fix EmuFleet sent to a device.
 *
 * **Not a reading from the device.** The console has no verb that reports a
 * position — `geo` is `fix`, `nmea` and `gnss`, all writes — so `get_location`
 * answers with what this app last sent, and with `null` before the first fix of
 * a session. Show `geo.location.neverSet` for the null case rather than `0, 0`.
 */
export interface LastFix {
  fix: Fix;
  /** Host-side heading. Never reached the device; see the file header. */
  bearingDegrees: number | null;
  source: FixSource;
  /** RFC 3339. */
  sentAt: string;
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

/** Which document a route was read from. A KMZ is the KML inside it. */
export type RouteFormat = "gpx" | "kml";

/** One recorded point. */
export interface RoutePoint {
  latitude: number;
  longitude: number;
  altitude: number | null;
  /** RFC 3339, when the document carried a time for this point. */
  timestamp: string | null;
}

/**
 * The bounding box of a route.
 *
 * Naive minima and maxima: a route crossing the +/-180 degree meridian reports
 * a box spanning almost the whole planet. Correct as an extent, wrong as a map
 * frame.
 */
export interface Bounds {
  north: number;
  south: number;
  east: number;
  west: number;
}

/** A parsed route. */
export interface Route {
  name: string | null;
  /** The file it was read from. */
  source: string | null;
  format: RouteFormat;
  points: RoutePoint[];
  /**
   * Problems that did not stop the document being read — most often a `<time>`
   * that could not be parsed, which costs the route its recorded pace but not
   * its shape. Show them; they are the only explanation the user gets for a
   * track playing at the assumed speed.
   */
  warnings: string[];
}

/** How a route should be played. */
export interface PlaybackOptions {
  /**
   * Wall-clock multiplier, {@link MIN_SPEED_MULTIPLIER} to
   * {@link MAX_SPEED_MULTIPLIER}. 1 is real time. It does not skip positions:
   * at 4x the same one-second grid goes out every 250 ms.
   */
  speedMultiplier: number;
  looping: boolean;
  /** Ground speed for legs with no usable timestamps, in metres per second. */
  defaultSpeedMps: number;
  /** Satellites reported with every fix, 1-12. */
  satellites: number;
  /**
   * Use the document's own timestamps when it has a complete, non-decreasing
   * set. Off replays a recorded track at `defaultSpeedMps`.
   */
  useDocumentTime: boolean;
}

/** The defaults `load_route` applies when `options` is omitted. */
export const DEFAULT_PLAYBACK_OPTIONS: PlaybackOptions = {
  speedMultiplier: 1,
  looping: false,
  defaultSpeedMps: 13.4,
  satellites: 9,
  useDocumentTime: true,
};

/** One position on the one-second grid. */
export interface RouteSample {
  /** Seconds of route time since the start. */
  offsetSeconds: number;
  latitude: number;
  longitude: number;
  altitude: number | null;
  /** Host-side heading, degrees clockwise from true north. */
  bearingDegrees: number;
  speedMps: number;
  speedKnots: number;
}

/** Where a device's route currently is. */
export type PlaybackState =
  /** Loaded, and nothing plays it. At the start, or where a seek put it. */
  | "idle"
  | "playing"
  /** Held at its current sample; `play_route` resumes from here. */
  | "paused"
  /** Ran off the end without looping. */
  | "finished";

/** What a route amounts to, for a UI describing it before it plays. */
export interface RouteSummary {
  /** Changes on each load. Read `route_preview` again when it changes. */
  id: number;
  name: string | null;
  source: string | null;
  format: RouteFormat;
  pointCount: number;
  sampleCount: number;
  distanceMetres: number;
  durationSeconds: number;
  bounds: Bounds | null;
  /** True when the document's own timestamps set the pace. */
  timed: boolean;
  first: Coordinate;
  last: Coordinate;
  /** See {@link Route.warnings}. */
  warnings: string[];
}

/** The whole of a device's playback state. */
export interface RouteStatus {
  deviceId: string;
  state: PlaybackState;
  route: RouteSummary;
  /** Index of the next sample to be sent. */
  index: number;
  total: number;
  elapsedSeconds: number;
  totalSeconds: number;
  speedMultiplier: number;
  looping: boolean;
  /** How many times the route has restarted. 0 on the first pass. */
  lap: number;
  /** The sample the marker sits on. */
  current: RouteSample | null;
}

/**
 * One tick of a playing route. Payload of {@link EVENT_ROUTE_PROGRESS}. A
 * seek that sends a fix while the route does not play sends one too.
 */
export interface RouteProgress {
  deviceId: string;
  /** The {@link RouteSummary.id} of the route this tick belongs to. */
  routeId: number;
  state: PlaybackState;
  /** Index of the sample this event describes. */
  index: number;
  total: number;
  elapsedSeconds: number;
  totalSeconds: number;
  latitude: number;
  longitude: number;
  altitude: number | null;
  /** Host-side heading; see the file header. */
  bearingDegrees: number;
  speedMps: number;
  speedKnots: number;
  lap: number;
  speedMultiplier: number;
  /**
   * Set when this tick could not be delivered. Playback tolerates four failures
   * in a row and gives up on the fifth, with the last message still attached
   * and `state` already `"finished"`.
   */
  error: string | null;
}

/** One point of a {@link RoutePreview}. */
export interface PathPoint {
  latitude: number;
  longitude: number;
}

/**
 * A loaded route's path, made short (at most about 500 points) for the map.
 * `route_preview` answers with it, once per {@link RouteSummary.id}.
 */
export interface RoutePreview {
  routeId: number;
  points: PathPoint[];
}

/** A saved place. Saved places are for every device. */
export interface Place {
  id: string;
  name: string;
  latitude: number;
  longitude: number;
  altitude: number | null;
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/** The argument to `set_location`, as `{ request: SetLocationRequest }`. */
export interface SetLocationRequest {
  deviceId: string;
  latitude: number;
  longitude: number;
  altitude?: number | null;
  /** 1-12. */
  satellites?: number | null;
  /** Knots. */
  speedKnots?: number | null;
  /** Remembered for the UI only; never sent to the device. */
  bearingDegrees?: number | null;
}

/** The argument to `load_route`, as `{ request: LoadRouteRequest }`. */
export interface LoadRouteRequest {
  deviceId: string;
  /** Absolute path to a GPX, KML or KMZ file on this machine. */
  path: string;
  /**
   * Planning options. Anything that changes the timeline belongs here, because
   * the plan is built at load time. `speedMultiplier` can also be changed later
   * with `set_route_speed`, because it is not part of the plan.
   */
  options?: PlaybackOptions | null;
}

/** The argument to `save_place`, as `{ request: SavePlaceRequest }`. */
export interface SavePlaceRequest {
  name: string;
  latitude: number;
  longitude: number;
  altitude?: number | null;
}

/** The argument to `build_nmea`, as `{ request: BuildNmeaRequest }`. */
export interface BuildNmeaRequest {
  latitude: number;
  longitude: number;
  altitude?: number | null;
  satellites?: number | null;
  speedKnots?: number | null;
  bearingDegrees?: number | null;
}

/**
 * A generated pair of NMEA sentences, each with a correct XOR checksum.
 *
 * `$GPRMC` is the only one that carries a heading, which is the only route this
 * feature has to a bearing at all.
 */
export interface NmeaSentences {
  gga: string;
  rmc: string;
}

/** `send_nmea` answers with the console's own reply. */
export type SendNmeaReply = ConsoleReply;

// ---------------------------------------------------------------------------
// Constants, mirrored from the Rust side
// ---------------------------------------------------------------------------

/** Tauri event a playing route emits, per tick and per state change. */
export const EVENT_ROUTE_PROGRESS = "geo-route-progress";

/** Bounds on {@link PlaybackOptions.speedMultiplier}. */
export const MIN_SPEED_MULTIPLIER = 0.1;
/** See {@link MIN_SPEED_MULTIPLIER}. */
export const MAX_SPEED_MULTIPLIER = 10;

/** The sampling grid, in seconds of route time. */
export const SAMPLE_INTERVAL_SECONDS = 1;

/** The file types the route loader reads. The content decides, not the name. */
export const ROUTE_FILE_EXTENSIONS = ["gpx", "kml", "kmz"] as const;

/** Longest saved place name, in characters. */
export const MAX_PLACE_NAME_CHARS = 60;

/** Most samples a plan may hold: 24 hours at 1 Hz. */
export const MAX_SAMPLES = 86_400;

/** Most points a route document may contribute. */
export const MAX_ROUTE_POINTS = 200_000;

/** Satellites reported when a caller does not say. */
export const DEFAULT_SATELLITES = 9;

/** Longest legal NMEA 0183 sentence, `$` and `*hh` included. */
export const MAX_SENTENCE_LENGTH = 82;

/** The only two sentence types the emulator claims to understand. */
export const SUPPORTED_NMEA_PREFIXES = ["$GPGGA", "$GPRMC"] as const;

/** Metres per second in one knot. Confirmed on the wire, not looked up. */
export const KNOT_MPS = 1852 / 3600;

/** Metres per second to knots, the unit `geo fix` takes. */
export function mpsToKnots(mps: number): number {
  return mps / KNOT_MPS;
}

/** Knots to metres per second, for displaying a speed the Rust side sent. */
export function knotsToMps(knots: number): number {
  return knots * KNOT_MPS;
}
