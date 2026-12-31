// Runs one Appium session with an app that is open in EmuFleet: reads the screen, finds and taps a button, goes back,
// takes a picture and ends the session. Stops with an error at the first step that does not do its work.
// Usage: node scripts/appium-session.mjs <address of adb> <package/activity> <text of a button> <file for the picture>
// It expects an Appium server with the UiAutomator2 driver on port 4723.
import { writeFileSync } from "node:fs";

const [address, component, button, picture] = process.argv.slice(2);
const [appPackage, appActivity] = component.split("/");
const SERVER = "http://127.0.0.1:4723";
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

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
  console.log(
    `${method} ${path.replace(/\/session\/[^/]+/, "/session")}: ${Date.now() - began} ms`,
  );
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
      "appium:appPackage": appPackage,
      "appium:appActivity": appActivity,
      "appium:noReset": true,
      "appium:skipDeviceInitialization": true,
      "appium:skipUnlock": true,
    },
  },
});
const session = `/session/${sessionId}`;
try {
  const find = () =>
    call("POST", `${session}/element`, {
      using: "xpath",
      value: `//*[@text="${button}"]`,
    });
  const element = await until(`the button "${button}"`, 30_000, find);
  const before = await call("GET", `${session}/source`);
  await call("POST", `${session}/element/${element[ELEMENT]}/click`, {});
  await until("another screen after the tap", 20_000, async () => {
    return (await call("GET", `${session}/source`)) !== before;
  });
  await call("POST", `${session}/back`, {});
  await until("the first screen after back", 20_000, find);
  const png = await call("GET", `${session}/screenshot`);
  writeFileSync(picture, Buffer.from(png, "base64"));
} finally {
  await call("DELETE", session);
}
console.log("The Appium session works.");
