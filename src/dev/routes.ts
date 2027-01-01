/** Two proxies and a VPN for `next dev`. An app uses the first one. */

import { emit } from "@tauri-apps/api/event";

import {
  EGRESS_CHANGED_EVENT,
  type EgressError,
  type EgressLibrary,
  type RouteCheck,
} from "@/types/egress";

type Args = Record<string, unknown> | undefined;

const ago = (minutes: number) =>
  new Date(Date.now() - minutes * 60_000).toISOString();

const check = (minutes: number, latencyMs: number | null): RouteCheck => ({
  at: ago(minutes),
  ok: latencyMs !== null,
  exitIp: latencyMs === null ? null : "203.0.113.24",
  country: latencyMs === null ? null : "DE",
  latencyMs,
  error:
    latencyMs === null ? "The route did not answer within 15 seconds." : null,
});

const base = { tags: [], createdAt: ago(9000), updatedAt: ago(9000) };

function library(): EgressLibrary {
  return {
    proxies: [
      {
        ...base,
        kind: "proxy",
        id: "berlin",
        name: "Berlin",
        tags: ["work"],
        protocol: "socks5",
        host: "de.proxy.example",
        port: 1080,
        username: "anna",
        hasSecret: true,
        detail: null,
        lastCheck: check(12, 182),
      },
      {
        ...base,
        kind: "proxy",
        id: "old",
        name: "Old office",
        protocol: "http",
        host: "198.51.100.7",
        port: 3128,
        username: null,
        hasSecret: false,
        detail: null,
        lastCheck: check(50, null),
      },
    ],
    vpns: [
      {
        ...base,
        kind: "vpn",
        id: "home",
        name: "Home",
        protocol: "wireguard",
        endpoint: "vpn.example:51820",
        addresses: ["10.7.0.2/32"],
        dns: ["10.7.0.1"],
        lastCheck: null,
      },
    ],
  };
}

export function routeHandlers(): Record<string, (args: Args) => unknown> {
  const saved = library();
  const find = (args: Args) => {
    const all = [...saved.proxies, ...saved.vpns];
    const route = all.find((entry) => entry.id === args?.id);
    if (!route) throw new Error(`no route ${String(args?.id)}`);
    return route;
  };
  return {
    egress_library: () => saved,
    egress_core_status: () => ({
      installed: false,
      version: null,
      needed: false,
    }),
    egress_check: async (args) => {
      await new Promise((done) => setTimeout(done, 900));
      const result = check(0, 164);
      find(args).lastCheck = result;
      void emit(EGRESS_CHANGED_EVENT);
      return result;
    },
    egress_check_history: () =>
      [164, 182, null, 190, 171, 240].map((ms, index) => check(index * 40, ms)),
    egress_delete: (args) => {
      if (args?.id === "berlin") {
        const refusal: EgressError = {
          kind: "assigned",
          message: "Notes uses this route. Choose another network there first.",
        };
        throw refusal;
      }
      saved.proxies = saved.proxies.filter((entry) => entry.id !== args?.id);
      saved.vpns = saved.vpns.filter((entry) => entry.id !== args?.id);
      return null;
    },
    egress_update: (args) =>
      Object.assign(find(args), { name: args?.name ?? find(args).name }),
  };
}
