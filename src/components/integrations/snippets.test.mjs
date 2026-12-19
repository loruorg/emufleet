import assert from "node:assert/strict";
import test from "node:test";

import {
  canTry,
  EXAMPLES,
  examplePath,
  LANGUAGES,
  manualEntry,
  snippet,
} from "./snippets.ts";

const target = {
  baseUrl: "http://127.0.0.1:47321",
  tokenFile: "/Users/me/Library/Application Support/EmuFleet/api-token",
  device: "Pixel 8",
};

const byId = (id) => EXAMPLES.find((example) => example.id === id);

test("every example reads the token from its file and holds no token", () => {
  for (const example of EXAMPLES) {
    for (const language of LANGUAGES) {
      const text = snippet(language, example, target);
      assert.ok(
        text.includes("http://127.0.0.1:47321"),
        `${language} ${example.id}`,
      );
      assert.ok(
        text.includes("EmuFleet/api-token"),
        `${language} ${example.id} reads the token file`,
      );
      assert.ok(text.includes("Bearer"), `${language} ${example.id}`);
      assert.ok(!text.includes("{id}"), `${language} ${example.id} left {id}`);
    }
  }
});

test("device paths are encoded", () => {
  assert.equal(
    examplePath(byId("startDevice"), "Pixel 8"),
    "/v1/devices/Pixel%208/start",
  );
  assert.ok(
    snippet("curl", byId("stopDevice"), target).includes(
      "/v1/devices/Pixel%208/stop",
    ),
  );
});

test("only reads can be tried", () => {
  const tried = EXAMPLES.filter(canTry).map((example) => example.id);
  assert.deepEqual(tried, ["listDevices", "openapi"]);
});

test("curl sends a POST and the MCP body", () => {
  const text = snippet("curl", byId("mcpListTools"), target);
  assert.ok(text.includes("-X POST"));
  assert.ok(
    text.includes(`-d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'`),
  );
  assert.ok(text.endsWith("http://127.0.0.1:47321/mcp"));
});

test("python bodies are python literals", () => {
  const text = snippet("python", byId("mcpCallTool"), target);
  assert.ok(
    text.includes(
      `json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_devices", "arguments": {}}})`,
    ),
    text,
  );
});

test("go reads the token file with os and trims it with strings", () => {
  for (const id of ["mcpListTools", "listDevices"]) {
    const text = snippet("go", byId(id), target);
    assert.ok(text.includes('"os"') && text.includes('"strings"'), id);
    assert.ok(text.includes("strings.TrimSpace(string(token))"), id);
  }
});

test("a path with a quote stays one shell word", () => {
  const text = snippet("curl", byId("listDevices"), {
    ...target,
    tokenFile: "/Users/o'neil/api-token",
  });
  assert.ok(text.includes(`$(cat '/Users/o'\\''neil/api-token')`), text);
});

test("powershell sends no Accept header", () => {
  const text = snippet("powershell", byId("mcpListTools"), target);
  assert.ok(!text.includes("Accept"));
  assert.ok(text.includes("-Method Post"));
});

test("the manual entry has the HTTP shape or the bridge", () => {
  const bridge = { command: "/Apps/emufleet", args: ["--mcp-stdio"] };
  const http = JSON.parse(
    manualEntry("http", "http://127.0.0.1:47321/mcp", "tok", bridge),
  );
  assert.deepEqual(http.mcpServers.emufleet, {
    type: "http",
    url: "http://127.0.0.1:47321/mcp",
    headers: { Authorization: "Bearer tok" },
  });
  const stdio = JSON.parse(manualEntry("stdio", "", "tok", bridge));
  assert.deepEqual(stdio.mcpServers.emufleet, bridge);
  assert.ok(!JSON.stringify(stdio).includes('tok"'));
});
