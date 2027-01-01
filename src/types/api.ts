/**
 * Types for the local API and MCP server.
 *
 * These mirror `src-tauri/src/api/mod.rs` (`ApiStatus`) and
 * `src-tauri/src/api/traffic.rs` (`RequestRow`) field for field.
 *
 * Commands:
 * - `api_status` -> ApiStatus
 * - `api_set_enabled({ enabled })` -> ApiStatus
 * - `api_set_port({ port })` -> ApiStatus (1024 to 65535)
 * - `api_set_bridge_options({ launchFromBridge?, clientsUseBridge? })` ->
 *   ApiStatus
 * - `api_reveal_token` -> string (created on first use)
 * - `api_rotate_token` -> string
 * - `api_recent_requests` -> ApiRequestRow[] (last 50, oldest first)
 *
 * Events:
 * - `api-request`: one ApiRequestRow per answered request
 * - `api-status`: ApiStatus, when the server starts or stops, or the token
 *   changes
 *
 * A bind failure (port in use) is not a command error: `api_set_enabled`
 * resolves, and the status has `running: false` and an `error` sentence.
 */

export const API_DEFAULT_PORT = 47321;

export const API_REQUEST_EVENT = "api-request";
export const API_STATUS_EVENT = "api-status";

export interface ApiStatus {
  /** Persisted choice. */
  enabled: boolean;
  /** Whether the server is listening now. */
  running: boolean;
  port: number;
  /** `http://127.0.0.1:<port>`. REST routes are under `/v1`. */
  url: string;
  /** `http://127.0.0.1:<port>/mcp`. */
  mcp_url: string;
  token_present: boolean;
  /** The token file. Examples read the token from it. */
  token_path: string;
  /** Why an enabled server is not running, such as a port in use. */
  error: string | null;
  requests_served: number;
  /** RFC 3339. */
  started_at: string | null;
  /** Absolute path of the `emufleet-mcp` stdio bridge, when installed. */
  bridge_path: string | null;
  /** This executable. `<app_path> --mcp-stdio` is the same bridge. */
  app_path: string | null;
  /** A tool call through the stdio bridge starts the app when it is off. */
  launch_from_bridge: boolean;
  /** AI clients use the stdio bridge, so no client config holds the token. */
  clients_use_bridge: boolean;
}

/** One answered request. Never carries a body, token or shell command. */
export interface ApiRequestRow {
  /** RFC 3339. */
  at: string;
  method: string;
  /** Path only, no query string. */
  path: string;
  /** The MCP tool a `tools/call` ran. */
  tool: string | null;
  status: number;
  ms: number;
}
