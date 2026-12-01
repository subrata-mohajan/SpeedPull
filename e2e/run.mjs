// End-to-end: browser extension → native host → SpeedPull app, in headless Edge.
// Needs the debug builds (testserver, speedpull-app, speedpull-host) and extension/dist/chromium.
// Passes when the app (started cold by the host) finishes the file, the browser's copy is gone and the
// file carries Mark-of-the-Web. Exits 1 with a reason otherwise.
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const BIN = path.join(ROOT, "target", "debug");
const EXT_DIR = path.join(ROOT, "extension", "dist", "chromium");
const EXT_ID = "gjgikeaencpcbahdaemmeagemkkepfih";
const HOST_NAME = "io.github.subratamohajan.speedpull";
const EDGE = process.env.EDGE_PATH || "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe";
const DOWNLOADS = process.env.E2E_DOWNLOADS || path.join(os.homedir(), "Downloads");
const SIZE = 50 * 1024 * 1024;
const SERVER_PORT = 8765;
const CDP_PORT = 9339;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log("[e2e]", ...a);

/** Polls `check` every `every` ms until it returns a truthy value or `ms` passes. */
async function waitFor(what, ms, check, every = 500) {
  const end = Date.now() + ms;
  for (;;) {
    const v = await check().catch(() => undefined);
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await sleep(every);
  }
}

/** One native message through speedpull-host.exe, as the browser would send it. */
function hostCall(msg) {
  return new Promise((resolve, reject) => {
    const p = spawn(path.join(BIN, "speedpull-host.exe"), [], { stdio: ["pipe", "pipe", "pipe"] });
    const out = [];
    const timer = setTimeout(() => (p.kill(), reject(new Error("host timed out"))), 30000);
    p.stdout.on("data", (d) => out.push(d));
    p.on("error", reject);
    p.on("close", () => {
      clearTimeout(timer);
      const buf = Buffer.concat(out);
      if (buf.length < 4) return reject(new Error("no reply from host"));
      resolve(JSON.parse(buf.subarray(4, 4 + buf.readUInt32LE(0)).toString()));
    });
    const body = Buffer.from(JSON.stringify(msg));
    const len = Buffer.alloc(4);
    len.writeUInt32LE(body.length);
    p.stdin.end(Buffer.concat([len, body]));
  });
}

const killApp = () => {
  try {
    execFileSync("taskkill", ["/IM", "speedpull-app.exe", "/F"], { stdio: "ignore" });
  } catch {
    // not running
  }
};

/** Minimal CDP client over Node's built-in WebSocket. */
async function cdp(wsUrl) {
  const ws = new WebSocket(wsUrl);
  await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
  let id = 0;
  const pending = new Map();
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.id && pending.has(m.id)) pending.get(m.id)(m);
  };
  const call = (method, params = {}) =>
    new Promise((res) => {
      const i = ++id;
      pending.set(i, res);
      ws.send(JSON.stringify({ id: i, method, params }));
    });
  const evaluate = async (expression) => {
    const m = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (m.result?.exceptionDetails) throw new Error(m.result.exceptionDetails.exception?.description);
    return m.result?.result?.value;
  };
  return { call, evaluate, close: () => ws.close() };
}

const cdpJson = async (p, init) => (await fetch(`http://127.0.0.1:${CDP_PORT}${p}`, init)).json();

async function main() {
  const procs = [];
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "sp-e2e-edge-"));
  let downloaded;
  let browser;
  try {
    for (const f of ["testserver.exe", "speedpull-app.exe", "speedpull-host.exe"]) {
      if (!fs.existsSync(path.join(BIN, f))) throw new Error(`missing ${f}: build it first`);
    }
    if (!fs.existsSync(path.join(EXT_DIR, "manifest.json"))) throw new Error("missing extension build");
    fs.mkdirSync(DOWNLOADS, { recursive: true });
    const before = new Set(fs.readdirSync(DOWNLOADS));

    procs.push(spawn(path.join(BIN, "testserver.exe"), ["--size", "50M", "--per-conn", "5M", "--port", String(SERVER_PORT)], { stdio: "ignore" }));
    await waitFor("test server", 15000, async () => (await fetch(`http://127.0.0.1:${SERVER_PORT}/file`, { method: "HEAD" })).ok);

    // First start registers the native host for Edge; then close the app so the real test is a cold start.
    killApp();
    procs.push(spawn(path.join(BIN, "speedpull-app.exe"), ["--background"], { stdio: "ignore" }));
    await waitFor("app pipe", 30000, async () => (await hostCall({ type: "ping" })).ok);
    killApp();
    await waitFor("app to stop", 10000, async () => (await hostCall({ type: "ping" })).ok === false);
    log("host registered, app closed");

    procs.push(
      spawn(EDGE, [
        "--headless=new",
        `--user-data-dir=${profile}`,
        `--remote-debugging-port=${CDP_PORT}`,
        `--load-extension=${EXT_DIR}`,
        "--no-first-run",
        "--no-default-browser-check",
        "about:blank",
      ], { stdio: "ignore" }),
    );
    const version = await waitFor("Edge DevTools", 30000, () => cdpJson("/json/version"));
    browser = await cdp(version.webSocketDebuggerUrl);

    // Opening the popup wakes the extension's service worker.
    await cdpJson(`/json/new?chrome-extension://${EXT_ID}/popup.html`, { method: "PUT" });
    const sw = await waitFor("extension service worker not found", 15000, async () =>
      (await cdpJson("/json/list")).find((t) => t.type === "service_worker" && t.url.includes(EXT_ID)),
    ).catch(() => {
      throw new Error("extension service worker not found (did Edge load the extension?)");
    });
    const ext = await cdp(sw.webSocketDebuggerUrl);
    // A freshly loaded extension's worker is still starting: a download fired now would be missed.
    await waitFor("extension listener", 15000, () => ext.evaluate(`chrome.downloads.onCreated.hasListeners()`));
    log("extension loaded");

    await browser.call("Target.createTarget", { url: `http://127.0.0.1:${SERVER_PORT}/file?e2e=1` });
    downloaded = await waitFor("SpeedPull to finish the file", 90000, async () => {
      const name = fs.readdirSync(DOWNLOADS).find((n) => !before.has(n) && !n.endsWith(".part"));
      const p = name && path.join(DOWNLOADS, name);
      return p && fs.statSync(p).size === SIZE ? p : undefined;
    }, 1000);
    log("file finished:", path.basename(downloaded));

    // The extension's title carries the hand-off error ("SpeedPull — <reason>"), so report it first.
    const title = await ext.evaluate(`chrome.action.getTitle({})`);
    if (title !== "SpeedPull") throw new Error(`extension reports a problem: ${title}`);
    // The app can finish before the host's reply reaches the extension, which then erases the browser copy.
    const listItems = () =>
      ext.evaluate(`chrome.downloads.search({}).then(d => d.map(x => x.state + "/" + x.bytesReceived + "/" + (x.error || "")))`);
    const erased = await waitFor("browser entry to be erased", 15000, async () => (await listItems()).length === 0).catch(
      () => false,
    );
    if (!erased) {
      const items = await listItems();
      const t = await ext.evaluate(`chrome.action.getTitle({})`);
      const fresh = fs.readdirSync(DOWNLOADS).filter((n) => !before.has(n));
      const app = (await hostCall({ type: "ping" }).catch(() => ({}))).ok ? "running" : "not running";
      throw new Error(
        `browser still lists downloads ${JSON.stringify(items)} (extension: ${t}; app ${app}; new files ${JSON.stringify(fresh)}): hand-off did not erase them`,
      );
    }

    // The app moves the finished file into place, then writes the mark: allow a moment between the two.
    const zone = await waitFor("Mark-of-the-Web", 10000, async () => fs.readFileSync(`${downloaded}:Zone.Identifier`, "utf8"));
    if (!zone.includes("ZoneId=3")) throw new Error(`no Mark-of-the-Web: ${JSON.stringify(zone)}`);
    ext.close();
    log("ok: cold start, hand-off, browser entry erased, Mark-of-the-Web present");
  } finally {
    if (browser) {
      await browser.call("Browser.close").catch(() => {});
      browser.close();
    }
    killApp();
    for (const p of procs) p.kill();
    await sleep(1000);
    if (downloaded) fs.rmSync(downloaded, { force: true });
    fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
  }
}

main().then(
  () => process.exit(0),
  (e) => {
    console.error("[e2e] FAILED:", e.message);
    process.exit(1);
  },
);
