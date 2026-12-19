/** Wire types for pause and resume (`src-tauri/src/vmstate`). */

/** The `device-paused` event. */
export interface PausedEvent {
  id: string;
  paused: boolean;
}
