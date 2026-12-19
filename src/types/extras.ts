/**
 * Wire types for shake, links, cameras and the gallery import
 * (`src-tauri/src/extras`).
 */

export type CameraSource =
  | { kind: "emulated" }
  | { kind: "virtualScene" }
  | { kind: "webcam"; id: string }
  | { kind: "none" };

export type Facing = "front" | "back";

export interface Cameras {
  front: CameraSource;
  back: CameraSource;
}

/** A host webcam, by the emulator's name (`webcam0`) and the host's. */
export interface Webcam {
  id: string;
  name: string;
}

export type MediaKind = "image" | "video" | "other";

export interface ImportItem {
  path: string;
  name: string;
  kind: MediaKind;
  remote: string;
}

export interface ImportPlan {
  items: ImportItem[];
  skipped: { path: string; reason: string }[];
}

/** How one file of an import went. */
export interface Copied {
  path: string;
  remote: string;
  kind: MediaKind;
  error: string | null;
}
