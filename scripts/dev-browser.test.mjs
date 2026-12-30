import assert from "node:assert/strict";
import { test } from "node:test";

import {
  chromePath,
  contextOptions,
  playwright,
  signedInBrowser,
  storedState,
} from "./dev-browser.mjs";
import { FAKE_TOKEN, freePort, serve } from "./dev-test-support.mjs";
import { ToolError } from "./proto-common.mjs";

// Launching needs a Chrome and `npm ci` in frontend/; without either the
// launching tests are skipped and say why.
function cannotLaunch() {
  try {
    chromePath();
    playwright();
    return false;
  } catch (error) {
    return error.message;
  }
}

// A stand-in for the dev frontend: a page that draws what the browser had
// stored when it loaded, a moment late as the app does, and then remembers a
// Reading view the way a real run leaves one behind.
const PAGE = `<!doctype html><html><head><title>fake app</title>
<meta name="viewport" content="width=device-width, initial-scale=1"></head><body>
<div id="root"></div>
<script>
  const had = JSON.stringify(Object.fromEntries(Object.entries(localStorage)));
  localStorage.setItem("hatchdoor.noteReadingView", "1");
  setTimeout(() => {
    const main = document.createElement("main");
    main.textContent = had + " width=" + innerWidth +
      " dark=" + matchMedia("(prefers-color-scheme: dark)").matches;
    document.getElementById("root").append(main);
  }, 150);
</script></body></html>`;

function fakeFrontend() {
  const cookies = new Set();
  return serve((request, response) => {
    cookies.add(request.headers.cookie);
    response.writeHead(200, { "content-type": "text/html" }).end(PAGE);
  }).then((server) => ({ ...server, cookies }));
}

const signIn = async () => ({ name: "hatchdoor_sign_in_f4ke", value: FAKE_TOKEN });

test("a fresh browser holds the theme and What's new as seen, and no view", () => {
  assert.deepEqual(Object.fromEntries(storedState({ theme: "dark" })), {
    "hatchdoor.theme": "dark",
    hatchdoor_whats_new_seen: "999999.0.0",
  });
});

test("a size is one proto-new captures at, touch on the small ones", () => {
  const phone = contextOptions({ size: "phone", theme: "dark" });
  assert.deepEqual(phone.viewport, { width: 390, height: 844 });
  assert.equal(phone.hasTouch, true);
  assert.equal(phone.serviceWorkers, "block");
  assert.equal(phone.colorScheme, "dark");
  const desktop = contextOptions({ size: "desktop", theme: "light" });
  assert.deepEqual(desktop.viewport, { width: 1440, height: 900 });
  assert.equal(desktop.hasTouch, false);
});

test("an unknown size or theme, or a frontend that is down, is refused", async () => {
  await assert.rejects(signedInBrowser({ size: "watch" }), ToolError);
  await assert.rejects(signedInBrowser({ theme: "sepia" }), ToolError);
  await assert.rejects(
    signedInBrowser({ frontendPort: await freePort(), signIn }),
    (error) =>
      error instanceof ToolError &&
      /did not answer.*just dev-start/.test(error.message) &&
      !error.message.includes(FAKE_TOKEN),
  );
});

test(
  "the page comes back drawn and signed in, with nothing left from the run before",
  { skip: cannotLaunch() },
  async () => {
    const frontend = await fakeFrontend();
    try {
      for (const run of ["first", "second"]) {
        const app = await signedInBrowser({
          size: "phone",
          theme: "dark",
          frontendPort: frontend.port,
          signIn,
        });
        try {
          const page = await app.open("/v/some-vault/n/some-note");
          // Read at once: `open` returned only after the late draw.
          const text = await page.textContent("#root main");
          const had = JSON.parse(text.slice(0, text.indexOf(" width=")));
          assert.deepEqual(
            had,
            {
              "hatchdoor-dev-browser": "1",
              "hatchdoor.theme": "dark",
              hatchdoor_whats_new_seen: "999999.0.0",
            },
            `${run} run`,
          );
          assert.match(text, / width=390 dark=true$/);
          // No script of the page can read the sign-in.
          assert.equal(await page.evaluate(() => document.cookie), "");

          // What the check itself changes outlives a reload in the same run.
          await page.evaluate(() => localStorage.setItem("hatchdoor.theme", "light"));
          await app.open("/");
          assert.match(await page.textContent("#root main"), /"hatchdoor.theme":"light"/);
          assert.match(await page.textContent("#root main"), /"hatchdoor.noteReadingView":"1"/);
          // In a second tab of the same browser as well.
          const tab = await app.context.newPage();
          await tab.goto(app.origin);
          await tab.waitForSelector("#root main");
          assert.match(await tab.textContent("#root main"), /"hatchdoor.theme":"light"/);
        } finally {
          await app.close();
        }
      }
      assert.ok(frontend.cookies.has(`hatchdoor_sign_in_f4ke=${FAKE_TOKEN}`));
    } finally {
      await frontend.close();
    }
  },
);
