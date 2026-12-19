"use client";

import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";

import { messageOf } from "@/hooks/use-fleet";
import { API_STATUS_EVENT } from "@/types/api";
import {
  INTEGRATIONS_CHANGED_EVENT,
  type IntegrationClient,
  type IntegrationsChanged,
  integrationsList,
} from "@/types/integrations";

export interface IntegrationsState {
  /** `null` until the first read answers. */
  clients: IntegrationClient[] | null;
  error: string | null;
  reload: () => Promise<void>;
  /** Put one client's fresh status in place without a full read. */
  replace: (client: IntegrationClient) => void;
  /** The last change the backend made on its own, such as after a rotation. */
  lastChange: IntegrationsChanged | null;
}

/**
 * Every AI client and what its file says about EmuFleet. Re-read when the
 * backend reports a change, and when the API's port or token changes, since
 * either one can make an entry stale.
 */
export function useIntegrations(): IntegrationsState {
  const [clients, setClients] = useState<IntegrationClient[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [lastChange, setLastChange] = useState<IntegrationsChanged | null>(
    null,
  );
  const live = useRef(true);

  const reload = useCallback(async () => {
    try {
      const next = await integrationsList();
      if (!live.current) return;
      setClients(Array.isArray(next) ? next : []);
      setError(null);
    } catch (failure) {
      if (live.current) setError(messageOf(failure));
    }
  }, []);

  const replace = useCallback((client: IntegrationClient) => {
    setClients(
      (prev) =>
        prev?.map((item) => (item.id === client.id ? client : item)) ?? prev,
    );
  }, []);

  useEffect(() => {
    live.current = true;
    void reload();
    const subscriptions = [
      listen<IntegrationsChanged>(INTEGRATIONS_CHANGED_EVENT, (event) => {
        if (!live.current) return;
        setLastChange(event.payload);
        void reload();
      }),
      listen(API_STATUS_EVENT, () => {
        if (live.current) void reload();
      }),
    ];
    return () => {
      live.current = false;
      for (const subscription of subscriptions) {
        void subscription.then((unlisten) => unlisten()).catch(() => {});
      }
    };
  }, [reload]);

  return { clients, error, reload, replace, lastChange };
}
