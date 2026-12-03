// README screenshots: `mise run screenshots -- <url printed by serve>`.
//
// Drives a headless Chrome (throwaway profile) over the DevTools protocol,
// using Node's built-in WebSocket, so it needs no npm packages. Captures
// 1440x860 at 2x in light mode: the most severe signal selected
// (graph.png), then with its code open (code.png). Chrome's path can be
// overridden with CHROME. Resize the results with `sips --resampleWidth 1800`.
import { spawn } from "node:child_process";
import { writeFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [url, out] = process.argv.slice(2);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const CHROME = process.env.CHROME ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const chrome = spawn(CHROME, [
  "--headless=new", "--remote-debugging-port=9333", "--no-first-run", "--no-default-browser-check",
  `--user-data-dir=${mkdtempSync(join(process.env.TMPDIR ?? tmpdir(), "shots-"))}`,
  "--hide-scrollbars", "about:blank",
], { stdio: "ignore" });
try {
  let targets;
  for (let i = 0; i < 50 && !targets; i++) {
    try { targets = await (await fetch("http://127.0.0.1:9333/json")).json(); } catch { await sleep(200); }
  }
  const page = targets.find((t) => t.type === "page");
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener("open", r));
  let id = 0; const waiting = new Map();
  ws.addEventListener("message", (e) => { const m = JSON.parse(e.data); waiting.get(m.id)?.(m); waiting.delete(m.id); });
  const send = (method, params = {}) => new Promise((r) => { waiting.set(++id, r); ws.send(JSON.stringify({ id, method, params })); });
  const evalJs = async (expr) => (await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true })).result?.result?.value;
  const shot = async (name) => {
    const r = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(join(out, name), Buffer.from(r.result.data, "base64"));
    console.log("wrote", name);
  };
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 860, deviceScaleFactor: 2, mobile: false });
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
  await send("Page.navigate", { url });
  for (let i = 0; i < 100; i++) { if (await evalJs("!!document.querySelector('.svelte-flow__node-decl')")) break; await sleep(200); }
  await sleep(1200);
  // Select the most severe signal: the graph centres on it with its
  // callers lit. Then open its code.
  await evalJs("document.querySelector('.signal')?.click()");
  await sleep(1500);
  await shot("graph.png");
  await evalJs("document.body.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', bubbles: true}))");
  await sleep(2500);
  await shot("code.png");
  ws.close();
} finally {
  chrome.kill();
}
