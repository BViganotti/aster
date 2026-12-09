// Optional Playwright smoke test for the Playground.
//
// Playwright is intentionally not a repository dependency. Install
// `playwright-core` in a scratch directory and run:
//
//   NODE_PATH=/path/to/node_modules ASTER_URL=... node tests/playground.cjs
//
// The script edits the editor, compiles, inspects SSA, runs WASM, and checks
// the output. It uses the locally installed Chrome binary unless
// PLAYWRIGHT_CHROME is set.

"use strict";

const fs = require("fs");
const { chromium } = require("playwright-core");

const url = process.env.ASTER_URL || process.argv[2];
if (!url) {
  console.error("usage: ASTER_URL=http://127.0.0.1:PORT/?token=... node tests/playground.cjs");
  process.exit(2);
}

const chromeCandidates = [
  process.env.PLAYWRIGHT_CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].filter(Boolean);
const executablePath = chromeCandidates.find((path) => fs.existsSync(path));
if (!executablePath) {
  console.error("no Chrome executable found");
  process.exit(2);
}

(async () => {
  const browser = await chromium.launch({ executablePath, headless: true });
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  page.on("console", (message) => {
    if (message.type() === "error") errors.push(message.text());
  });

  await page.goto(url, { waitUntil: "load" });
  await page.waitForFunction(
    () => document.body.dataset.testStatus === "compiled",
    null,
    { timeout: 20000 }
  );

  const source = "fn main() -> i32 {\n    let x = 3;\n    if x > 2 { print(42); x } else { 0 }\n}\n";
  await page.fill("#editor", source);
  await page.click("#run");
  await page.waitForFunction(
    () => document.body.dataset.testOutput === "42\n",
    null,
    { timeout: 20000 }
  );

  await page.click('.tab[data-tab="ssa"]');
  const ssa = await page.textContent("#ssa");
  if (!ssa || !ssa.includes("phi")) {
    throw new Error("SSA tab does not show a phi node");
  }
  await page.click('.tab[data-tab="diagnostics"]');
  const diagnostics = await page.textContent("#diagnostics");
  if (!diagnostics.includes("No diagnostics")) {
    throw new Error("unexpected diagnostics: " + diagnostics);
  }
  await page.click('.tab[data-tab="output"]');
  const output = await page.textContent("#console");
  const returned = await page.textContent("#return");
  if (!output.includes("42")) throw new Error("output console missing 42");
  if (!returned.includes("3")) throw new Error("return value missing 3");
  if (errors.length) throw new Error("browser errors: " + errors.join(" | "));

  console.log(JSON.stringify({ ok: true, output, returned, ssa_has_phi: true }));
  await browser.close();
})().catch((error) => {
  console.error(error && error.stack ? error.stack : String(error));
  process.exit(1);
});
