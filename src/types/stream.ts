/**
 * Types for live device tiles and input injection.
 *
 * These mirror the serde shapes in `src-tauri/src/stream/` and
 * `src-tauri/src/commands/stream.rs` exactly. Every struct there is
 * `#[serde(rename_all = "camelCase")]`, so the field names below are the wire
 * names.
 *
 * **Frames come from one of two sources.** The emulator's gRPC service
 * pushes a frame when the screen changes, up to the rate asked for. Without
 * it, a frame is one `adb exec-out screencap -p`, which measured 135 ms on a
 * flat UI screen and 540-780 ms on a wallpapered one; the backend then backs
 * off rather than queueing, so a frame says the rate it achieves.
 *
 * **Coordinates go in tile space.** Send the click where it happened, in the
 * tile's own units, plus the tile's size and how the frame is fitted into it.
 * The backend maps it through the frame's real dimensions, which is the only
 * thing that stays correct when a device rotates.
 */

/* -------------------------------------------------------------------------- */
/* Shared                                                                     */
/* -------------------------------------------------------------------------- */

/** A device's screen size in pixels, as its most recent frame reported it. */
export interface Geometry {
  width: number;
  height: number;
}

/** Which path carried an input event to the device. */
export type InputPath = "grpc" | "console" | "adb";

/* -------------------------------------------------------------------------- */
/* Frames                                                                     */
/* -------------------------------------------------------------------------- */

/** The default tile rate, and the most the tile rate setting allows. */
export const DEFAULT_TILE_FPS = 2;
export const MAX_FPS = 15;

/** Bytes before the pixels in a frame message (`src-tauri/src/stream/wire.rs`). */
export const FRAME_HEADER_LEN = 48;

/** How the pixels after the header are encoded. */
export type FramePixels = "unchanged" | "png" | "rgba";

const PIXEL_KINDS: readonly FramePixels[] = ["unchanged", "png", "rgba"];

/** One frame message, read from its header. */
export interface FrameMessage {
  streamId: number;
  /** Rises by one for each capture in the stream. */
  seq: number;
  pixels: FramePixels;
  /** Size of the pixels sent: smaller than the device for a reduced frame. */
  width: number;
  height: number;
  /** The device's screen size, rotated as the device is. */
  sourceWidth: number;
  sourceHeight: number;
  byteLen: number;
  captureMs: number;
  waitMs: number;
  effectiveFps: number;
  requestedFps: number;
  backedOff: boolean;
  /** The pixel bytes, a view into the message. Empty when unchanged. */
  body: Uint8Array<ArrayBuffer>;
}

/**
 * Read a frame message. `null` for a message that is not one this version
 * of the app can read; the caller drops it.
 */
export function parseFrame(buffer: ArrayBuffer): FrameMessage | null {
  if (buffer.byteLength < FRAME_HEADER_LEN) return null;
  const view = new DataView(buffer);
  if (view.getUint8(0) !== 1) return null;
  const pixels = PIXEL_KINDS[view.getUint8(1)];
  if (!pixels) return null;
  const u32 = (offset: number) => view.getUint32(offset, true);
  const message: FrameMessage = {
    streamId: u32(4),
    seq: u32(8),
    pixels,
    width: u32(12),
    height: u32(16),
    sourceWidth: u32(20),
    sourceHeight: u32(24),
    byteLen: u32(28),
    captureMs: u32(32),
    waitMs: u32(36),
    effectiveFps: view.getFloat32(40, true),
    requestedFps: view.getFloat32(44, true),
    backedOff: (view.getUint8(2) & 1) === 1,
    body: new Uint8Array(buffer, FRAME_HEADER_LEN),
  };
  if (
    pixels === "rgba" &&
    message.body.byteLength !== message.width * message.height * 4
  ) {
    return null;
  }
  return message;
}

/** A capture that did not produce a frame. The stream tries again. */
export interface FrameProblem {
  kind: "problem";
  deviceId: string;
  streamId: number;
  seq: number;
  /** What was attempted and what the tool said. Safe to show as-is. */
  message: string;
  consecutiveFailures: number;
  /** When the next attempt starts. */
  retryInMs: number;
}

/** Why a stream ended. */
export type StopReason = "requested" | "replaced" | "deviceStopped";

/** The end of a stream. */
export interface StreamStopped {
  kind: "stopped";
  deviceId: string;
  streamId: number;
  frames: number;
  reason: StopReason;
  /** The last failure, when the device stopped while captures failed. */
  detail: string | null;
}

/** A JSON message on a stream's channel. Frames are raw bytes. */
export type StreamNotice = FrameProblem | StreamStopped;

/** A stream that is running, from `list_device_streams`. */
export interface StreamStatus {
  /** The label of the window that reads the stream. */
  window: string;
  deviceId: string;
  streamId: number;
  requestedFps: number;
  frames: number;
  runningSecs: number;
  /** The screen size last seen, when one has been. */
  geometry: Geometry | null;
}

/** The largest picture a stream's view shows, in device pixels. */
export interface DisplaySize {
  width: number;
  height: number;
}

/* -------------------------------------------------------------------------- */
/* Input                                                                      */
/* -------------------------------------------------------------------------- */

/**
 * How the UI fits a frame into its tile. Must match what the tile actually
 * does, or every tap lands off target.
 *
 * - `contain` (default): the whole frame is visible with bars on two sides.
 * - `cover`: the tile is filled and the frame is cropped.
 * - `fill`: the frame is stretched, ignoring its aspect ratio.
 */
export type Fit = "contain" | "cover" | "fill";

/** The tile's size, in the same units as the click. */
export interface Tile {
  width: number;
  height: number;
}

/** Where a click happened, in the tile the user clicked in. */
export interface TilePoint {
  tile: Tile;
  x: number;
  y: number;
  /** Optional; defaults to `contain`. */
  fit?: Fit;
}

/** One step of a live pointer gesture, for `send_pointer`. */
export type PointerPhase = "down" | "move" | "up" | "cancel";

/** A point in device pixels, already clamped into the frame. */
export interface DevicePoint {
  x: number;
  y: number;
}

/** What one device did with an injected gesture. */
export interface Injected {
  deviceId: string;
  path: InputPath;
  /** True when the preferred path failed and the other one was used. */
  fellBack: boolean;
  /**
   * Something the user should know: a key name no key layout declares, a swipe
   * rebuilt out of console pointer moves. `null` when there is nothing to say.
   */
  note: string | null;
}

/** A device in a sync group that was deliberately not sent to. */
export interface Skipped {
  deviceId: string;
  reason: string;
}

/** A device that was sent to and failed. */
export interface InputFailure {
  deviceId: string;
  message: string;
}

/** What an injection did, across every device it reached. */
export interface InputOutcome {
  /** Every device the gesture reached, the driven one first. */
  delivered: Injected[];
  /** Group members that were deliberately skipped: paused, or size unknown. */
  skipped: Skipped[];
  /**
   * Devices that were sent to and failed. A follower failing does **not** undo
   * the gesture on the device the user touched, so this is a warning, not an
   * error.
   */
  failures: InputFailure[];
  /** Where the gesture landed on the driven device. */
  points: DevicePoint[];
  /** The screen size the transform used. */
  geometry: Geometry | null;
  /**
   * True when the click was on a letterbox bar rather than on the picture. The
   * gesture was still sent, clamped onto the nearest edge pixel; a tile that
   * would rather ignore such clicks can check this and warn.
   */
  outsidePicture: boolean;
}

/* -------------------------------------------------------------------------- */
/* Sync groups                                                                */
/* -------------------------------------------------------------------------- */

/**
 * What to do when the devices in a group do not share a screen size.
 *
 * - `scaleToEachDevice` (default): rescale each point through the target's own
 *   screen, so a tap lands in the same *place* on a different resolution.
 * - `requireIdentical`: refuse any gesture with coordinates unless every device
 *   matches the leader exactly.
 *
 * A key press and a line of text have no coordinates, so `requireIdentical`
 * does not block them.
 */
export type MismatchPolicy = "scaleToEachDevice" | "requireIdentical";

/** One sync group. */
export interface SyncGroup {
  id: string;
  name: string;
  /** The device the user drives. Only the leader can drive the group. */
  leaderId: string;
  /** The devices that copy it. Never contains the leader. */
  followerIds: string[];
  /** False while the whole group is paused. */
  enabled: boolean;
  /** Individual members that are paused but still in the group. */
  pausedIds: string[];
  policy: MismatchPolicy;
  createdAt: string;
}

/** What to send when creating or editing a group. */
export interface GroupSpec {
  name: string;
  leaderId: string;
  followerIds: string[];
  /** Optional; defaults to `scaleToEachDevice`. */
  policy?: MismatchPolicy;
}

/** The largest group the backend will store, and the longest name it accepts. */
export const MAX_GROUP_MEMBERS = 64;
export const MAX_GROUP_NAME_LEN = 80;

/** Every device in a group, leader first. */
export function groupMembers(group: SyncGroup): string[] {
  return [group.leaderId, ...group.followerIds];
}

/** Whether a device is currently receiving this group's gestures. */
export function isReceiving(group: SyncGroup, deviceId: string): boolean {
  return (
    group.enabled &&
    group.followerIds.includes(deviceId) &&
    !group.pausedIds.includes(deviceId)
  );
}
