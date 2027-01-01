/** The local API and two AI clients for `next dev`. */

import type { IntegrationClient } from "@/types/integrations";

type Args = Record<string, unknown> | undefined;

const ago = (seconds: number) =>
  new Date(Date.now() - seconds * 1000).toISOString();

const CLIENTS: IntegrationClient[] = [
  {
    id: "claude-code",
    name: "Claude Code",
    category: "cli",
    transport: "stdio",
    detected: true,
    connected: true,
    current: true,
    configPath: "/Users/dev/.claude.json",
    displayPath: "~/.claude.json",
    error: null,
  },
  {
    id: "cursor",
    name: "Cursor",
    category: "editor",
    transport: "http",
    detected: true,
    connected: false,
    current: false,
    configPath: "/Users/dev/.cursor/mcp.json",
    displayPath: "~/.cursor/mcp.json",
    error: null,
  },
];

const REQUESTS = [
  ["POST", "/mcp", "control_computer_app", 200, 38],
  ["GET", "/v1/apps", null, 200, 4],
  ["POST", "/mcp", "screenshot_computer_app", 200, 212],
  ["POST", "/v1/tools/open_computer_app", null, 200, 640],
  ["POST", "/mcp", "list_computer_apps", 200, 6],
] as const;

export function connectHandlers(): Record<string, (args: Args) => unknown> {
  const clients = CLIENTS.map((client) => ({ ...client }));
  const change = (args: Args, connected: boolean) => {
    const client = clients.find((entry) => entry.id === args?.id);
    if (!client) throw new Error(`no client ${String(args?.id)}`);
    client.connected = connected;
    client.current = connected;
    return client;
  };
  return {
    api_status: () => ({
      enabled: true,
      running: true,
      port: 47321,
      url: "http://127.0.0.1:47321",
      mcp_url: "http://127.0.0.1:47321/mcp",
      token_present: true,
      token_path: "/Users/dev/Library/Application Support/emufleet/api-token",
      error: null,
      requests_served: 1284,
      started_at: ago(3600),
      bridge_path: "/Applications/EmuFleet.app/Contents/MacOS/emufleet-mcp",
      app_path: "/Applications/EmuFleet.app/Contents/MacOS/EmuFleet",
      launch_from_bridge: true,
      clients_use_bridge: true,
    }),
    api_recent_requests: () =>
      REQUESTS.map(([method, path, tool, status, ms], index) => ({
        at: ago(12 + index * 47),
        method,
        path,
        tool,
        status,
        ms,
      })),
    integrations_list: () => clients,
    integrations_add: (args) => ({
      client: change(args, true),
      apiTurnedOn: false,
      apiError: null,
    }),
    integrations_remove: (args) => change(args, false),
    integrations_try: (args) => ({
      status: 200,
      ms: 4,
      body: JSON.stringify(
        { path: args?.path, ready: true, apps: [] },
        null,
        2,
      ),
      truncated: false,
    }),
  };
}
