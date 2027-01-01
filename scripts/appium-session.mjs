// Runs one Appium session with an app that is open in EmuFleet: reads the screen, finds and taps a button, goes back,
// uses the clipboard, takes a picture and ends the session. Stops with an error at the first step that does not do its
// work.
// Usage: node scripts/appium-session.mjs <address of adb> <text of a button> <text of its page> <port for the driver>
//   <file for the picture>
// It expects an Appium server with the UiAutomator2 driver on port 4723.
import { writeFileSync } from "node:fs";

const [address, button, page, systemPort, picture] = process.argv.slice(2);
const SERVER = "http://127.0.0.1:4723";
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
const WORDS = "from Appium";

async function call(method, path, body) {
  const began = Date.now();
  const answer = await fetch(SERVER + path, {
    method,
    headers: { "content-type": "application/json" },
    body: body && JSON.stringify(body),
  });
  const { value } = await answer.json();
  if (!answer.ok)
    throw new Error(`${method} ${path}: ${value?.message ?? answer.status}`);
  const step = path.replace(/\/session\/[^/]+/, "/session");
  console.log(`${address} ${method} ${step}: ${Date.now() - began} ms`);
  return value;
}

async function until(what, limit, check) {
  const end = Date.now() + limit;
  while (true) {
    const found = await check().catch(() => null);
    if (found) return found;
    if (Date.now() > end) throw new Error(`Not in time: ${what}`);
    await new Promise((done) => setTimeout(done, 500));
  }
}

await until("the Appium server", 60_000, () => fetch(`${SERVER}/status`));
const { sessionId } = await call("POST", "/session", {
  capabilities: {
    alwaysMatch: {
      platformName: "Android",
      "appium:automationName": "UiAutomator2",
      "appium:udid": address,
      "appium:systemPort": Number(systemPort),
    },
  },
});
const session = `/session/${sessionId}`;
const mobile = (name, args) =>
  call("POST", `${session}/execute/sync`, {
    script: `mobile: ${name}`,
    args: [args],
  });
try {
  const find = (text) => () =>
    call("POST", `${session}/element`, {
      using: "xpath",
      value: `//*[contains(@text, "${text}")]`,
    });
  // The app was open before the session, and it still is.
  const element = await until(`the button "${button}"`, 30_000, find(button));
  await call("POST", `${session}/element/${element[ELEMENT]}/click`, {});
  // Only then "back" leaves this page and not the app.
  await until(`the page with "${page}"`, 20_000, find(page));
  await call("GET", `${session}/source`);
  await call("POST", `${session}/back`, {});
  await until("the first screen after back", 20_000, find(button));

  const content = Buffer.from(WORDS).toString("base64");
  await mobile("setClipboard", { content, contentType: "plaintext" });
  const clip = await mobile("getClipboard", {});
  if (Buffer.from(clip, "base64").toString() !== WORDS)
    throw new Error(`The clipboard has ${clip}`);
  const contexts = await call("GET", `${session}/contexts`);
  if (!contexts.includes("NATIVE_APP"))
    throw new Error(`The contexts are ${contexts}`);

  const png = await call("GET", `${session}/screenshot`);
  writeFileSync(picture, Buffer.from(png, "base64"));
} finally {
  await call("DELETE", session);
}
console.log(`The Appium session at ${address} works.`);
