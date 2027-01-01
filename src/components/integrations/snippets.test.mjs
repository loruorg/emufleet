import assert from "node:assert/strict";
import test from "node:test";

import {
  canTry,
  EXAMPLES,
  LANGUAGES,
  manualEntry,
  snippet,
} from "./snippets.ts";

const target = {
  baseUrl: "http://127.0.0.1:47321",
  tokenFile: "/Users/me/Library/Application Support/EmuFleet/api-token",
  app: "Andy's Notes",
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
    }
  }
});

test("the name of an app is in the body, with its quote", () => {
  const curl = snippet("curl", byId("openApp"), target);
  assert.ok(curl.includes(`-d '{"app_id":"Andy'\\''s Notes"}'`), curl);
  const shell = snippet("powershell", byId("closeApp"), target);
  assert.ok(shell.includes(`$body = '{"app_id":"Andy''s Notes"}'`), shell);
});

test("only reads can be tried", () => {
  const tried = EXAMPLES.filter(canTry).map((example) => example.id);
  assert.deepEqual(tried, ["listApps", "openapi"]);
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
      `json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "list_computer_apps", "arguments": {}}})`,
    ),
    text,
  );
});

test("go reads the token file with os and trims it with strings", () => {
  for (const id of ["mcpListTools", "listApps"]) {
    const text = snippet("go", byId(id), target);
    assert.ok(text.includes('"os"') && text.includes('"strings"'), id);
    assert.ok(text.includes("strings.TrimSpace(string(token))"), id);
  }
});

test("a path with a quote stays one shell word", () => {
  const text = snippet("curl", byId("listApps"), {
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
