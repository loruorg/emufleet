/**
 * Ready-to-run requests against the local API, in five languages.
 *
 * Pure text generation with no imports, so `snippets.test.mjs` runs it under
 * plain `node --test`. Each example reads the token from the token file when
 * it runs, so neither the screen nor a copy holds the token.
 */

export type Language = "curl" | "javascript" | "python" | "go" | "powershell";

export const LANGUAGES: readonly Language[] = [
  "curl",
  "javascript",
  "python",
  "go",
  "powershell",
];

export const LANGUAGE_LABELS: Record<Language, string> = {
  curl: "cURL",
  javascript: "JavaScript",
  python: "Python",
  go: "Go",
  powershell: "PowerShell",
};

export type ExampleId =
  | "listDevices"
  | "startDevice"
  | "screenshot"
  | "stopDevice"
  | "openapi"
  | "mcpListTools"
  | "mcpCallTool";

type Json = string | number | boolean | null | Json[] | { [key: string]: Json };

export interface Example {
  id: ExampleId;
  group: "rest" | "mcp";
  method: "GET" | "POST";
  /** `{id}` stands for the device. */
  path: string;
  body?: Json;
}

export const EXAMPLES: readonly Example[] = [
  { id: "listDevices", group: "rest", method: "GET", path: "/v1/devices" },
  {
    id: "startDevice",
    group: "rest",
    method: "POST",
    path: "/v1/devices/{id}/start",
  },
  {
    id: "screenshot",
    group: "rest",
    method: "POST",
    path: "/v1/devices/{id}/screenshot",
  },
  {
    id: "stopDevice",
    group: "rest",
    method: "POST",
    path: "/v1/devices/{id}/stop",
  },
  { id: "openapi", group: "rest", method: "GET", path: "/v1/openapi.json" },
  {
    id: "mcpListTools",
    group: "mcp",
    method: "POST",
    path: "/mcp",
    body: { jsonrpc: "2.0", id: 1, method: "tools/list" },
  },
  {
    id: "mcpCallTool",
    group: "mcp",
    method: "POST",
    path: "/mcp",
    body: {
      jsonrpc: "2.0",
      id: 2,
      method: "tools/call",
      params: { name: "list_devices", arguments: {} },
    },
  },
];

/** Stands for a device when the fleet is empty. */
export const DEVICE_PLACEHOLDER = "DEVICE_ID";

export interface SnippetTarget {
  /** `http://127.0.0.1:<port>`. */
  baseUrl: string;
  /** Absolute path of the token file. */
  tokenFile: string;
  /** A device id or name, unencoded. */
  device: string;
}

/** The request path with the device filled in. */
export function examplePath(example: Example, device: string): string {
  return example.path.replace("{id}", encodeURIComponent(device));
}

/** Only reads are sent for real from the screen. */
export function canTry(example: Example): boolean {
  return example.method === "GET";
}

const MCP_ACCEPT = "application/json, text/event-stream";

function pythonLiteral(value: Json): string {
  if (value === null) return "None";
  if (value === true) return "True";
  if (value === false) return "False";
  if (Array.isArray(value)) return `[${value.map(pythonLiteral).join(", ")}]`;
  if (typeof value === "object") {
    const fields = Object.entries(value).map(
      ([key, item]) => `${JSON.stringify(key)}: ${pythonLiteral(item)}`,
    );
    return `{${fields.join(", ")}}`;
  }
  return JSON.stringify(value);
}

/** `text` in single quotes for a POSIX shell. */
function shellQuoted(text: string): string {
  return `'${text.replaceAll("'", "'\\''")}'`;
}

function curl(example: Example, url: string, target: SnippetTarget): string {
  const lines = [`curl${example.method === "GET" ? "" : " -X POST"}`];
  lines.push(
    `-H "Authorization: Bearer $(cat ${shellQuoted(target.tokenFile)})"`,
  );
  if (example.body !== undefined) {
    lines.push(`-H "Content-Type: application/json"`);
    lines.push(`-H "Accept: ${MCP_ACCEPT}"`);
    lines.push(`-d '${JSON.stringify(example.body)}'`);
  }
  lines.push(url);
  return lines.join(" \\\n  ");
}

function javascript(
  example: Example,
  url: string,
  target: SnippetTarget,
): string {
  const options: string[] = [];
  if (example.method !== "GET") options.push(`  method: "POST",`);
  if (example.body === undefined) {
    options.push("  headers: { Authorization: `Bearer ${token}` },");
  } else {
    options.push(
      "  headers: {",
      "    Authorization: `Bearer ${token}`,",
      `    "Content-Type": "application/json",`,
      `    Accept: "${MCP_ACCEPT}",`,
      "  },",
      `  body: JSON.stringify(${JSON.stringify(example.body)}),`,
    );
  }
  return [
    `import { readFile } from "node:fs/promises";`,
    "",
    `const token = (await readFile(${JSON.stringify(target.tokenFile)}, "utf8")).trim();`,
    `const response = await fetch("${url}", {`,
    ...options,
    "});",
    "console.log(response.status, await response.json());",
  ].join("\n");
}

function python(example: Example, url: string, target: SnippetTarget): string {
  const lines = [
    "import json",
    "import urllib.request",
    "",
    `token = open(${JSON.stringify(target.tokenFile)}).read().strip()`,
    "request = urllib.request.Request(",
    `    "${url}",`,
  ];
  if (example.method !== "GET") lines.push(`    method="POST",`);
  if (example.body === undefined) {
    lines.push(`    headers={"Authorization": "Bearer " + token},`);
  } else {
    lines.push(
      `    data=json.dumps(${pythonLiteral(example.body)}).encode(),`,
      "    headers={",
      `        "Authorization": "Bearer " + token,`,
      `        "Content-Type": "application/json",`,
      `        "Accept": "${MCP_ACCEPT}",`,
      "    },",
    );
  }
  lines.push(
    ")",
    "with urllib.request.urlopen(request) as response:",
    "    print(response.status, json.load(response))",
  );
  return lines.join("\n");
}

function go(example: Example, url: string, target: SnippetTarget): string {
  const hasBody = example.body !== undefined;
  const imports = ['"fmt"', '"io"', '"net/http"', '"os"', '"strings"'];
  const body = hasBody
    ? `strings.NewReader(\`${JSON.stringify(example.body)}\`)`
    : "nil";
  const lines = [
    "package main",
    "",
    "import (",
    ...imports.map((name) => `\t${name}`),
    ")",
    "",
    "func main() {",
    `\ttoken, err := os.ReadFile(${JSON.stringify(target.tokenFile)})`,
    "\tif err != nil {",
    "\t\tpanic(err)",
    "\t}",
    `\trequest, err := http.NewRequest("${example.method}", "${url}", ${body})`,
    "\tif err != nil {",
    "\t\tpanic(err)",
    "\t}",
    `\trequest.Header.Set("Authorization", "Bearer "+strings.TrimSpace(string(token)))`,
  ];
  if (hasBody) {
    lines.push(
      `\trequest.Header.Set("Content-Type", "application/json")`,
      `\trequest.Header.Set("Accept", "${MCP_ACCEPT}")`,
    );
  }
  lines.push(
    "\tresponse, err := http.DefaultClient.Do(request)",
    "\tif err != nil {",
    "\t\tpanic(err)",
    "\t}",
    "\tdefer response.Body.Close()",
    "\tbody, _ := io.ReadAll(response.Body)",
    "\tfmt.Println(response.Status, string(body))",
    "}",
  );
  return lines.join("\n");
}

function powershell(
  example: Example,
  url: string,
  target: SnippetTarget,
): string {
  // Windows PowerShell 5.1 refuses an Accept header in -Headers, and the
  // server does not need one.
  const file = target.tokenFile.replaceAll("'", "''");
  const lines = [
    `$token = (Get-Content -Raw '${file}').Trim()`,
    `$headers = @{ Authorization = "Bearer $token" }`,
  ];
  const call = [
    "Invoke-RestMethod",
    ...(example.method === "GET" ? [] : ["-Method Post"]),
    `-Uri "${url}"`,
    "-Headers $headers",
  ];
  if (example.body !== undefined) {
    lines.push(`$body = '${JSON.stringify(example.body)}'`);
    // Windows PowerShell 5.1 sends a string body as ISO-8859-1 unless the
    // charset is named, so a name or path with "é" would arrive broken.
    call.push(`-ContentType "application/json; charset=utf-8"`, "-Body $body");
  }
  lines.push(call.join(" "));
  return lines.join("\n");
}

/** `example` as `language` code against `target`. */
export function snippet(
  language: Language,
  example: Example,
  target: SnippetTarget,
): string {
  const url = `${target.baseUrl}${examplePath(example, target.device)}`;
  switch (language) {
    case "curl":
      return curl(example, url, target);
    case "javascript":
      return javascript(example, url, target);
    case "python":
      return python(example, url, target);
    case "go":
      return go(example, url, target);
    case "powershell":
      return powershell(example, url, target);
  }
}

/** The MCP entry for a client that is not in the list. */
export function manualEntry(
  kind: "http" | "stdio",
  mcpUrl: string,
  token: string,
  bridge: { command: string; args: string[] },
): string {
  const entry =
    kind === "http"
      ? {
          type: "http",
          url: mcpUrl,
          headers: { Authorization: `Bearer ${token}` },
        }
      : bridge.args.length > 0
        ? { command: bridge.command, args: bridge.args }
        : { command: bridge.command };
  return JSON.stringify({ mcpServers: { emufleet: entry } }, null, 2);
}
