/**
 * One write in flight for each key, and the newest value wins.
 *
 * A drag makes values faster than a device can take them. A value that comes
 * while a write runs waits; a newer one replaces it. Each caller gets the
 * result of the write that sent its value or a newer one, so the last caller
 * always gets the device's answer to the last value.
 */

export type Settled<R> = { ok: true; value: R } | { ok: false; error: unknown };

interface Pending<T, R> {
  value: T;
  waiters: ((settled: Settled<R>) => void)[];
}

interface Lane<T, R> {
  running: boolean;
  pending: Pending<T, R> | null;
  /** When the last write ended, in ms since the epoch. */
  endedAt: number;
}

export interface LatestWriter<T, R> {
  /** Queue `value` for `key`. Resolves when a write with it or a newer value ends. */
  send: (key: string, value: T) => Promise<Settled<R>>;
}

/**
 * Make a writer. `gapMs` is the shortest time from the end of one write to
 * the start of the next for the same key.
 */
export function createLatestWriter<T, R>(
  write: (key: string, value: T) => Promise<R>,
  gapMs: number,
): LatestWriter<T, R> {
  const lanes = new Map<string, Lane<T, R>>();

  const pump = async (key: string, lane: Lane<T, R>): Promise<void> => {
    if (lane.running || !lane.pending) return;
    lane.running = true;
    const wait = lane.endedAt + gapMs - Date.now();
    if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
    // Taken after the wait, so a value that came during it is the one sent.
    const job = lane.pending;
    lane.pending = null;
    if (!job) {
      lane.running = false;
      return;
    }
    let settled: Settled<R>;
    try {
      settled = { ok: true, value: await write(key, job.value) };
    } catch (error) {
      settled = { ok: false, error };
    }
    lane.endedAt = Date.now();
    lane.running = false;
    for (const resolve of job.waiters) resolve(settled);
    void pump(key, lane);
  };

  return {
    send(key, value) {
      return new Promise<Settled<R>>((resolve) => {
        let lane = lanes.get(key);
        if (!lane) {
          lane = { running: false, pending: null, endedAt: 0 };
          lanes.set(key, lane);
        }
        if (lane.pending) {
          lane.pending.value = value;
          lane.pending.waiters.push(resolve);
        } else {
          lane.pending = { value, waiters: [resolve] };
        }
        void pump(key, lane);
      });
    },
  };
}
