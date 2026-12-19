/**
 * One shared poll per device and reading.
 *
 * An inspector section renders its summary whether it is open or closed and
 * its body only while open, so two components want the same reading at once.
 * A channel is one external store per device: it polls while the device is
 * armed and at least one subscriber looks, and both read the same object.
 *
 * No React and no Tauri here, so the logic runs under `node --test`.
 */

/* -------------------------------------------------------------------------
 * Async
 * ---------------------------------------------------------------------- */

export type Phase = "idle" | "loading" | "ready" | "error";

export interface Async<T> {
  phase: Phase;
  /** The last good reading. Kept through a reload and through an error. */
  value: T | null;
  /** A sentence safe to show a person. Null unless `phase` is `error`. */
  error: string | null;
  /**
   * Bumped on every successful read, whether or not the value changed.
   *
   * This is the arrival identity a trace needs: pass it to `useTraceBuffer`
   * so a device whose reading is steady still draws a moving trace instead of
   * one tick held forever.
   */
  seq: number;
}

const IDLE: Async<never> = { phase: "idle", value: null, error: null, seq: 0 };

/** An idle snapshot of the right type. Stable, so it is safe as a default. */
export function idle<T>(): Async<T> {
  return IDLE as unknown as Async<T>;
}

/**
 * The message out of a rejected Tauri call.
 *
 * Both `ConsoleError` and `GeoError` are `{ kind, message }`, and the message
 * always names the device and quotes the emulator, so it is worth showing
 * verbatim. Anything else is stringified rather than swallowed — the old code
 * sent failures to `console.error`, which the production build strips, so a
 * failed read looked exactly like an empty one.
 */
export function errorText(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message: unknown }).message;
    if (typeof message === "string" && message.length > 0) return message;
  }
  return String(error);
}

/* -------------------------------------------------------------------------
 * Channels
 * ---------------------------------------------------------------------- */

interface Entry<T> {
  state: Async<T>;
  subscribers: Set<() => void>;
  timer: ReturnType<typeof setInterval> | null;
  /** Guards against two polls overlapping on a slow console. */
  reading: boolean;
  /** The device can answer. Set by `arm`, kept when one subscriber leaves. */
  armed: boolean;
}

/**
 * A channel is a plain external store — no hooks live in it.
 *
 * {@link useChannel} is the one place that binds it to React, which keeps the
 * rules of hooks provable by reading a single function rather than by trusting
 * that a method on an object is only ever called from a component.
 */
export interface Channel<T> {
  /** Add a listener for one device. Returns the unsubscribe. */
  subscribe(deviceId: string, notify: () => void): () => void;
  /** The current state for a device. Referentially stable between changes. */
  snapshot(deviceId: string): Async<T>;
  /** Start or stop this device's poll, and read once if nothing has been. */
  arm(deviceId: string, enabled: boolean): void;
  /** Publish a value a write already read back, with no extra round trip. */
  put(deviceId: string, value: T): void;
  /** Force one read now. */
  refresh(deviceId: string): Promise<void>;
  /** Record a failure a caller handled, so every subscriber sees it. */
  fail(deviceId: string, error: unknown): void;
  /**
   * Read without subscribing.
   *
   * For an event handler or a command hint, which run outside render and must
   * not start a poll of their own.
   */
  peek(deviceId: string): Async<T>;
}

export function createChannel<T>(
  read: (deviceId: string) => Promise<T>,
  intervalMs: number,
): Channel<T> {
  const entries = new Map<string, Entry<T>>();

  const entryFor = (deviceId: string): Entry<T> => {
    let entry = entries.get(deviceId);
    if (!entry) {
      entry = {
        state: idle<T>(),
        subscribers: new Set(),
        timer: null,
        reading: false,
        armed: false,
      };
      entries.set(deviceId, entry);
    }
    return entry;
  };

  const publish = (entry: Entry<T>, next: Async<T>) => {
    entry.state = next;
    for (const notify of entry.subscribers) notify();
  };

  const load = async (deviceId: string) => {
    const entry = entryFor(deviceId);
    if (entry.reading) return;
    entry.reading = true;
    publish(entry, { ...entry.state, phase: "loading", error: null });
    try {
      const value = await read(deviceId);
      // A device that went down while the read was in flight stays idle.
      publish(entry, {
        phase: entry.armed ? "ready" : "idle",
        value,
        error: null,
        seq: entry.state.seq + 1,
      });
    } catch (error) {
      publish(entry, {
        phase: "error",
        value: entry.state.value,
        error: errorText(error),
        seq: entry.state.seq,
      });
    } finally {
      entry.reading = false;
    }
  };

  // The poll runs while the device is armed and anyone is looking. A body
  // that closes leaves its summary row polling.
  const retime = (deviceId: string) => {
    const entry = entryFor(deviceId);
    const wanted = entry.armed && entry.subscribers.size > 0 && intervalMs > 0;
    if (wanted && entry.timer === null) {
      entry.timer = setInterval(() => void load(deviceId), intervalMs);
    }
    if (!wanted && entry.timer !== null) {
      clearInterval(entry.timer);
      entry.timer = null;
    }
  };

  return {
    subscribe(deviceId, notify) {
      const entry = entryFor(deviceId);
      entry.subscribers.add(notify);
      retime(deviceId);
      return () => {
        entry.subscribers.delete(notify);
        retime(deviceId);
      };
    },

    snapshot(deviceId) {
      return entryFor(deviceId).state;
    },

    arm(deviceId, enabled) {
      const entry = entryFor(deviceId);
      entry.armed = enabled;
      if (!enabled) {
        // A device that went down keeps its last reading on screen but is
        // marked idle, because nothing here can be trusted any more.
        if (entry.state.phase !== "idle") {
          publish(entry, { ...entry.state, phase: "idle", error: null });
        }
        retime(deviceId);
        return;
      }
      if (entry.state.phase === "idle") void load(deviceId);
      retime(deviceId);
    },

    put(deviceId, value) {
      const entry = entryFor(deviceId);
      publish(entry, {
        phase: "ready",
        value,
        error: null,
        seq: entry.state.seq + 1,
      });
    },

    refresh(deviceId) {
      return load(deviceId);
    },

    fail(deviceId, error) {
      const entry = entryFor(deviceId);
      publish(entry, {
        phase: "error",
        value: entry.state.value,
        error: errorText(error),
        seq: entry.state.seq,
      });
    },

    peek(deviceId) {
      return entries.get(deviceId)?.state ?? idle<T>();
    },
  };
}
