/**
 * Routes: saved proxies and VPNs, and which device sends its traffic through
 * which one.
 *
 * Mirrors `src-tauri/src/egress/` field for field (serde camelCase).
 *
 * The emulator speaks one proxy protocol only, HTTP. Every routed device
 * therefore talks to a local gateway on 127.0.0.1, and the gateway carries
 * each connection through the route. A route that fails blocks traffic; it
 * never falls back to a direct connection.
 *
 * Commands (errors reject with an `EgressError`):
 * - `egress_library` -> EgressLibrary
 * - `egress_save_proxy({ input: ProxyInput })` -> ProxyEntry
 * - `egress_update({ id, name?, tags? })` -> RouteEntry
 * - `egress_delete({ id })` -> void. Rejects with kind `assigned` while a
 *   device uses the route.
 * - `egress_import_preview({ text, defaultProtocol? })` -> ImportPreview.
 *   Accepts proxy lines, share links, a JSON export, or one or more
 *   WireGuard `.conf` texts. `defaultProtocol` applies to lines without a
 *   scheme; it is "http" when omitted.
 * - `egress_import_commit({ text, lines, defaultProtocol? })` ->
 *   ImportResult. `lines` are the `ImportItem.line` values to keep. The text
 *   is parsed again on the backend, so no secret travels back to the
 *   interface.
 * - `egress_read_import_file({ path })` -> string. The text of a file
 *   dropped on the import screen, 4 MB at most.
 * - `egress_export({ ids, format })` -> string. `ids: null` exports all.
 *   The text includes passwords and keys.
 * - `egress_export_file({ path, ids, format })` -> void. Writes the export
 *   to a file chosen in a save dialog, readable by its owner only.
 * - `egress_check({ id })` -> RouteCheck. Also stored as `lastCheck`.
 * - `egress_check_history({ id })` -> RouteCheck[] (newest first, up to 20)
 * - `egress_assign({ deviceId, routeId })` -> DeviceRoute. `routeId: null`
 *   sends the device direct again.
 * - `egress_device_route({ deviceId })` -> DeviceRoute
 * - `egress_core_status` -> CoreStatus
 * - `egress_core_install` -> CoreStatus (downloads the Xray core)
 *
 * Events:
 * - `egress-changed`: no payload. The library or an assignment changed.
 * - `egress-device`: DeviceRoute, when a device's route state changes.
 * - `egress-core-progress`: CoreProgress, during `egress_core_install`.
 */

export const EGRESS_CHANGED_EVENT = "egress-changed";
export const EGRESS_DEVICE_EVENT = "egress-device";
export const EGRESS_CORE_PROGRESS_EVENT = "egress-core-progress";

export type ProxyProtocol =
  | "http"
  | "https"
  | "socks4"
  | "socks5"
  | "shadowsocks"
  | "vless"
  | "vmess"
  | "trojan";

export type VpnProtocol = "wireguard";

/** Protocols that run through the downloaded Xray core. */
export const CORE_PROTOCOLS: readonly ProxyProtocol[] = [
  "vless",
  "vmess",
  "trojan",
];

export interface RouteCheck {
  /** RFC 3339. */
  at: string;
  ok: boolean;
  /** Public address the route exits from. */
  exitIp: string | null;
  /** ISO 3166-1 alpha-2, upper case. */
  country: string | null;
  /** Time for one HTTPS request through the route. */
  latencyMs: number | null;
  /** True when TCP port 853 (encrypted DNS) answered through the route. */
  dnsReachable: boolean | null;
  /** A sentence for the interface when `ok` is false. */
  error: string | null;
}

interface RouteBase {
  id: string;
  name: string;
  tags: string[];
  /** RFC 3339. */
  createdAt: string;
  updatedAt: string;
  lastCheck: RouteCheck | null;
}

export interface ProxyEntry extends RouteBase {
  kind: "proxy";
  protocol: ProxyProtocol;
  host: string;
  port: number;
  username: string | null;
  /** True when a password, key or UUID is stored. It never crosses IPC. */
  hasSecret: boolean;
  /**
   * Display only: the Shadowsocks cipher, or the Xray transport and
   * security, for example "ws · tls".
   */
  detail: string | null;
}

export interface VpnEntry extends RouteBase {
  kind: "vpn";
  protocol: VpnProtocol;
  /** Peer endpoint, `host:port`. */
  endpoint: string;
  /** Interface addresses, CIDR. */
  addresses: string[];
  dns: string[];
}

export type RouteEntry = ProxyEntry | VpnEntry;

export interface Assignment {
  deviceId: string;
  routeId: string;
}

export interface EgressLibrary {
  proxies: ProxyEntry[];
  vpns: VpnEntry[];
  assignments: Assignment[];
}

/**
 * Create (no `id`) or update (with `id`) a proxy. Give either `link` (any
 * proxy line or share link) or the fields.
 */
export interface ProxyInput {
  id?: string;
  name?: string;
  tags?: string[];
  link?: string;
  protocol?: ProxyProtocol;
  host?: string;
  port?: number;
  username?: string | null;
  /** Omitted keeps the stored secret on update; `null` clears it. */
  password?: string | null;
  /** Shadowsocks cipher, such as "chacha20-ietf-poly1305". */
  cipher?: string;
}

export interface ImportItem {
  /** 1-based line where the item starts. */
  line: number;
  kind: "proxy" | "vpn";
  ok: boolean;
  /** Display name. Never contains a secret. */
  name: string | null;
  protocol: ProxyProtocol | VpnProtocol | null;
  /** `host:port` of the proxy or VPN peer. */
  address: string | null;
  /** Id of a saved route with the same address and user. */
  duplicateOf: string | null;
  error: string | null;
}

export interface ImportPreview {
  /** "lines", "json" or "wireguard". */
  format: "lines" | "json" | "wireguard";
  items: ImportItem[];
}

export interface ImportResult {
  added: number;
  skipped: number;
  ids: string[];
}

/**
 * Which traffic of a device the route carries. Each value that is not the
 * route says why.
 *
 * The gateway carries every TCP connection. DNS goes through the route only
 * when encrypted DNS (port 853) answers through it; otherwise this computer's
 * resolver answers. Other UDP and IPv6 are blocked when the system image
 * allows root; otherwise they leave from this computer directly. Both guards
 * go on when the guest answers on adb, and are complete only when the boot
 * is complete.
 *
 * - dns `direct` / udp `direct`: the device has no route.
 * - dns `unchecked`: the route was never checked.
 * - dns `noEncryptedDns`: the last check did not reach port 853.
 * - dns `notYet` / udp `notYet`: the guard is not on yet.
 * - udp `noRoot`: the image has no `su`.
 */
export interface RouteCoverage {
  tcp: "route" | "direct";
  dns: "route" | "direct" | "unchecked" | "noEncryptedDns" | "notYet";
  udp: "blocked" | "direct" | "noRoot" | "notYet";
}

export interface DeviceRoute {
  deviceId: string;
  routeId: string | null;
  /**
   * - `direct`: no route.
   * - `pending`: saved, applies when the device starts.
   * - `active`: the device's traffic goes through the route now.
   * - `failed`: the route does not answer. Traffic is blocked, not sent
   *   direct.
   */
  state: "direct" | "pending" | "active" | "failed";
  coverage: RouteCoverage;
  error: string | null;
  bytesUp: number;
  bytesDown: number;
}

export interface CoreStatus {
  installed: boolean;
  version: string | null;
  /** True when a saved proxy needs the core. */
  needed: boolean;
}

export interface CoreProgress {
  received: number;
  total: number | null;
}

export interface EgressError {
  kind:
    | "invalid"
    | "notFound"
    | "assigned"
    | "unreachable"
    | "storage"
    | "core";
  message: string;
}
