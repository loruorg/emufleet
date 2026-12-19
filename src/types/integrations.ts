/**
 * Types for adding EmuFleet's MCP server to AI clients, and for the API
 * examples.
 *
 * These mirror `src-tauri/src/integrations/mod.rs` (`ClientStatus`,
 * `Installed`, `InstalledAll`, `Changed`) and
 * `src-tauri/src/integrations/examples.rs` (`Tried`) field for field.
 *
 * Commands:
 * - `integrations_list` -> IntegrationClient[] (every supported client)
 * - `integrations_add({ id })` -> IntegrationInstalled (turns the API on when
 *   it is off; refuses a client that is not installed)
 * - `integrations_add_all` -> IntegrationInstalledAll (every detected client
 *   that is not added or needs an update)
 * - `integrations_update({ id })` -> IntegrationInstalled
 * - `integrations_remove({ id })` -> IntegrationClient
 * - `integrations_remove_all` -> IntegrationRemovedAll
 * - `integrations_preview({ action, id? })` -> IntegrationPreview[] (the
 *   lines each client's file would change, token hidden; writes nothing)
 * - `integrations_try({ path })` -> IntegrationTried (GET under `/v1/` only,
 *   through the backend: the API refuses a webview origin)
 * - `integrations_save_openapi` -> string (path of the file written to the
 *   Downloads folder)
 *
 * Events:
 * - `integrations-changed`: IntegrationsChanged, after an add, update or
 *   remove, and after a token rotation, a port change or the API turning on
 *   rewrote the clients that have EmuFleet.
 *
 * A file that does not parse is never changed: the command rejects with a
 * sentence that names the file, and the client's `error` carries it. Before
 * each write, the file as it was is kept beside it as
 * `<name>.emufleet-backup`.
 */

import { invoke } from "@tauri-apps/api/core";
import type { UnlistenFn } from "@tauri-apps/api/event";
import { listen } from "@tauri-apps/api/event";

export const INTEGRATIONS_CHANGED_EVENT = "integrations-changed";

export type IntegrationCategory =
  "desktop-app" | "editor" | "editor-extension" | "cli";

/** `http` writes the URL and the token; `stdio` starts the bridge. */
export type IntegrationTransport = "http" | "stdio";

export interface IntegrationClient {
  id: string;
  name: string;
  category: IntegrationCategory;
  transport: IntegrationTransport;
  /** The client's config folder exists. */
  detected: boolean;
  /** The file has an `emufleet` entry, or one that points at EmuFleet. */
  connected: boolean;
  /** Every such entry has the current port and token, or the current bridge. */
  current: boolean;
  /** Absolute path of the client's global MCP config. */
  configPath: string;
  /** `configPath` with the home folder written as `~`. */
  displayPath: string;
  /** Why the file cannot be read or changed. */
  error: string | null;
}

export interface IntegrationFailure {
  id: string;
  name: string;
  error: string;
}

export interface IntegrationInstalled {
  client: IntegrationClient;
  /** The local API was off, and this call turned it on. */
  apiTurnedOn: boolean;
  /** Why the local API is not running, such as a port in use. */
  apiError: string | null;
}

export interface IntegrationInstalledAll {
  clients: IntegrationClient[];
  /** Ids written. */
  added: string[];
  failed: IntegrationFailure[];
  apiTurnedOn: boolean;
  apiError: string | null;
}

export interface IntegrationRemovedAll {
  clients: IntegrationClient[];
  /** Ids written. */
  removed: string[];
  failed: IntegrationFailure[];
}

export type IntegrationAction =
  "add" | "update" | "remove" | "addAll" | "removeAll";

/** The lines one client's file would change. */
export interface IntegrationPreview {
  id: string;
  name: string;
  displayPath: string;
  /** Line number, in the file now, of the first changed line. */
  firstLine: number;
  removed: string[];
  added: string[];
  createsFile: boolean;
  deletesFile: boolean;
  /** Why the write cannot be made. */
  error: string | null;
}

export type IntegrationsChangeReason =
  | "token"
  | "port"
  | "enabled"
  | "bridge"
  | "started"
  | "added"
  | "updated"
  | "removed";

export interface IntegrationsChanged {
  reason: IntegrationsChangeReason;
  /** Ids of the clients whose file was written. */
  updated: string[];
  failed: IntegrationFailure[];
}

export interface IntegrationTried {
  status: number;
  ms: number;
  /** Pretty-printed when it is JSON. */
  body: string;
  /** The body was cut at 64 KiB. */
  truncated: boolean;
}

/** The one state a row shows, from the client's fields. */
export type IntegrationState = "absent" | "ready" | "added" | "stale";

export function integrationState(client: IntegrationClient): IntegrationState {
  if (client.connected) return client.current ? "added" : "stale";
  return client.detected ? "ready" : "absent";
}

export function integrationsList(): Promise<IntegrationClient[]> {
  return invoke<IntegrationClient[]>("integrations_list");
}

export function integrationsAdd(id: string): Promise<IntegrationInstalled> {
  return invoke<IntegrationInstalled>("integrations_add", { id });
}

export function integrationsAddAll(): Promise<IntegrationInstalledAll> {
  return invoke<IntegrationInstalledAll>("integrations_add_all");
}

export function integrationsUpdate(id: string): Promise<IntegrationInstalled> {
  return invoke<IntegrationInstalled>("integrations_update", { id });
}

export function integrationsRemove(id: string): Promise<IntegrationClient> {
  return invoke<IntegrationClient>("integrations_remove", { id });
}

export function integrationsRemoveAll(): Promise<IntegrationRemovedAll> {
  return invoke<IntegrationRemovedAll>("integrations_remove_all");
}

export function integrationsPreview(
  action: IntegrationAction,
  id?: string,
): Promise<IntegrationPreview[]> {
  return invoke<IntegrationPreview[]>("integrations_preview", { action, id });
}

export function integrationsTry(path: string): Promise<IntegrationTried> {
  return invoke<IntegrationTried>("integrations_try", { path });
}

export function integrationsSaveOpenApi(): Promise<string> {
  return invoke<string>("integrations_save_openapi");
}

export function onIntegrationsChanged(
  handler: (change: IntegrationsChanged) => void,
): Promise<UnlistenFn> {
  return listen<IntegrationsChanged>(INTEGRATIONS_CHANGED_EVENT, (event) =>
    handler(event.payload),
  );
}
