/**
 * The status a device shows: `paused` for a running device that is paused,
 * else its own status. Every place that names a status reads it from here,
 * so a paused device reads the same in the list, on its screen, in its window
 * and on the wall.
 */
export function shownStatus(status: string, paused: boolean): string {
  return paused && status === "running" ? "paused" : status;
}
