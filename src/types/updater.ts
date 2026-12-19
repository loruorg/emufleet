/** Why this copy cannot replace itself (`updater::install::ManualReason`). */
export type ManualReason =
  "portable" | "nix" | "translocated" | "unpacked" | "development";

/** How this copy takes a new version (`updater::install::Install`). */
export type UpdateInstall =
  { kind: "inPlace" } | { kind: "manual"; reason: ManualReason };

/** `updater_check`: a newer version, or `null` when this is the latest. */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  /** RFC 3339. */
  date: string | null;
  notes: string | null;
  install: UpdateInstall;
  releaseUrl: string;
}

/** One message of the `updater_download` channel. */
export interface DownloadProgress {
  downloaded: number;
  /** `null` when the server sends no length. */
  total: number | null;
}
