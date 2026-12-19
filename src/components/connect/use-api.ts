"use client";

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

import { messageOf } from "@/hooks/use-fleet";
import type { ApiRequestRow, ApiStatus } from "@/types/api";

/** How many requests the screen keeps. The backend ring holds 50. */
const KEEP = 30;

export interface ApiState {
  status: ApiStatus | null;
  /** Newest first. */
  requests: ApiRequestRow[];
  /** Bumped on every live request. */
  pulse: number;
  /** The request that bumped `pulse`. */
  last: ApiRequestRow | null;
  error: string | null;
  busy: boolean;
  setEnabled: (enabled: boolean) => Promise<void>;
  setPort: (port: number) => Promise<void>;
  revealToken: () => Promise<string | null>;
  rotateToken: () => Promise<string | null>;
  setBridgeOptions: (options: {
    launchFromBridge?: boolean;
    clientsUseBridge?: boolean;
  }) => Promise<void>;
  reload: () => Promise<void>;
}

/** The local API server's state, its live traffic, and its controls. */
export function useApi(): ApiState {
  const [status, setStatus] = useState<ApiStatus | null>(null);
  const [requests, setRequests] = useState<ApiRequestRow[]>([]);
  const [pulse, setPulse] = useState(0);
  const [last, setLast] = useState<ApiRequestRow | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const live = useRef(true);

  const reload = useCallback(async () => {
    try {
      const [next, recent] = await Promise.all([
        invoke<ApiStatus>("api_status"),
        invoke<ApiRequestRow[]>("api_recent_requests"),
      ]);
      if (!live.current) return;
      setStatus(next);
      setRequests([...(recent ?? [])].reverse().slice(0, KEEP));
      setError(null);
    } catch (failure) {
      if (live.current) setError(messageOf(failure));
    }
  }, []);

  useEffect(() => {
    live.current = true;
    void reload();
    const subscriptions = [
      listen<ApiRequestRow>("api-request", (event) => {
        if (!live.current) return;
        setRequests((prev) => [event.payload, ...prev].slice(0, KEEP));
        setLast(event.payload);
        setPulse((value) => value + 1);
      }),
      listen<ApiStatus>("api-status", (event) => {
        if (live.current) setStatus(event.payload);
      }),
    ];
    return () => {
      live.current = false;
      for (const subscription of subscriptions) {
        void subscription.then((unlisten) => unlisten()).catch(() => {});
      }
    };
  }, [reload]);

  const run = useCallback(
    async <T>(work: () => Promise<T>): Promise<T | null> => {
      setBusy(true);
      try {
        const result = await work();
        await reload();
        return result;
      } catch (failure) {
        setError(messageOf(failure));
        return null;
      } finally {
        if (live.current) setBusy(false);
      }
    },
    [reload],
  );

  const setEnabled = useCallback(
    async (enabled: boolean) => {
      await run(() => invoke("api_set_enabled", { enabled }));
    },
    [run],
  );
  const setPort = useCallback(
    async (port: number) => {
      await run(() => invoke("api_set_port", { port }));
    },
    [run],
  );
  const revealToken = useCallback(
    () => run(() => invoke<string>("api_reveal_token")),
    [run],
  );
  const rotateToken = useCallback(
    () => run(() => invoke<string>("api_rotate_token")),
    [run],
  );
  const setBridgeOptions = useCallback(
    async (options: {
      launchFromBridge?: boolean;
      clientsUseBridge?: boolean;
    }) => {
      await run(() => invoke("api_set_bridge_options", options));
    },
    [run],
  );

  return {
    status,
    requests,
    pulse,
    last,
    error,
    busy,
    setEnabled,
    setPort,
    revealToken,
    rotateToken,
    setBridgeOptions,
    reload,
  };
}
