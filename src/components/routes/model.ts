import type { TFunction } from "i18next";

import { formatDate } from "@/lib/format";
import type {
  ProxyProtocol,
  RouteCheck,
  RouteEntry,
  VpnProtocol,
} from "@/types/egress";

/** The screen ids this surface registers. Any tab can push them. */
export const ROUTES = {
  proxies: "routes.proxies",
  proxy: "routes.proxy",
  vpns: "routes.vpns",
  vpn: "routes.vpn",
  /** Add a proxy, or edit one with `id`. */
  add: "routes.add",
  /** `kind`: "proxy" or "vpn". */
  import: "routes.import",
  /** `kind`: "proxy" or "vpn"; `ids`: a comma list, or none for all. */
  export: "routes.export",
  /** `device`: the device to route. */
  pick: "routes.pick",
} as const;

/** Protocol names are proper names: the same in every language. */
export const PROTOCOL_NAME: Record<ProxyProtocol | VpnProtocol, string> = {
  http: "HTTP",
  https: "HTTPS",
  socks4: "SOCKS4",
  socks5: "SOCKS5",
  shadowsocks: "Shadowsocks",
  vless: "VLESS",
  vmess: "VMess",
  trojan: "Trojan",
  wireguard: "WireGuard",
};

export const PROXY_PROTOCOLS: readonly ProxyProtocol[] = [
  "http",
  "https",
  "socks4",
  "socks5",
  "shadowsocks",
  "vless",
  "vmess",
  "trojan",
];

/** Protocols the form has fields for. The rest come in as a link. */
export const FIELD_PROTOCOLS: readonly ProxyProtocol[] = [
  "http",
  "https",
  "socks4",
  "socks5",
  "shadowsocks",
];

/** What a line with no scheme can be. */
export const LINE_PROTOCOLS: readonly ProxyProtocol[] = [
  "http",
  "https",
  "socks4",
  "socks5",
];

/** Common Shadowsocks ciphers, offered as suggestions. */
export const SS_CIPHERS: readonly string[] = [
  "chacha20-ietf-poly1305",
  "aes-256-gcm",
  "aes-128-gcm",
  "2022-blake3-aes-128-gcm",
  "2022-blake3-aes-256-gcm",
  "2022-blake3-chacha20-poly1305",
];

/** `host:port`, with an IPv6 host in brackets. */
export function hostPort(host: string, port: number): string {
  return host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;
}

/** Where a route goes: the proxy's address or the VPN peer. */
export function addressOf(route: RouteEntry): string {
  return route.kind === "proxy"
    ? hostPort(route.host, route.port)
    : route.endpoint;
}

export type CheckForm = "none" | "ok" | "failed" | "checking" | "queued";

/** The form of a route's check mark. */
export function checkForm(
  check: RouteCheck | null,
  checking: boolean,
  queued: boolean,
): CheckForm {
  if (checking) return "checking";
  if (queued) return "queued";
  if (!check) return "none";
  return check.ok ? "ok" : "failed";
}

/** The short result of a check: `DE · 182 ms`, or the word for failed. */
export function checkReadout(check: RouteCheck | null, t: TFunction): string {
  if (!check) return t("routes.check.never");
  if (!check.ok) return t("routes.check.failedShort");
  const parts = [
    check.country,
    check.latencyMs === null ? null : `${Math.round(check.latencyMs)} ms`,
  ].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : t("routes.check.okShort");
}

/** When the check ran, in the data face. */
export function checkWhen(check: RouteCheck | null): string | null {
  return check ? formatDate(check.at) : null;
}

/** Split a tag field: commas or spaces, no empties, no repeats. */
export function parseTags(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[,\n]/)
        .map((tag) => tag.trim())
        .filter(Boolean),
    ),
  ];
}
