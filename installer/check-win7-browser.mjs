// Opens ProxyFilterGUI's page in the bundled browser, headless, and checks that
// the interface is drawn and that nothing outside this computer is reachable.
// Used by check-win7-browser.ps1; needs Node 22 (built-in WebSocket).
//
//   node check-win7-browser.mjs <chrome.exe> <sign-in link> <browser flags...>
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inflateSync } from "node:zlib";

const [chrome, link, ...flags] = process.argv.slice(2);
const profile = mkdtempSync(join(tmpdir(), "pf-page-"));
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
// Its output is not read, so it must not be a pipe: a full one would stop it.
const browser = spawn(
  chrome,
  [
    ...flags,
    "--headless=new",
    "--remote-debugging-port=0",
    "--no-first-run",
    "--window-size=1200,800",
    `--user-data-dir=${profile}`,
    "--enable-logging",
    `--log-file=${join(profile, "browser.log")}`,
    "about:blank",
  ],
  { stdio: "ignore" },
);
const step = (text) => console.log(`step: ${text}`);
// Nothing here may leave the check waiting for ever.
const within = (what, promise, seconds = 60) =>
  Promise.race([
    promise,
    new Promise((_, fail) =>
      setTimeout(() => fail(new Error(`no answer: ${what}`)), seconds * 1000).unref(),
    ),
  ]);
setTimeout(() => {
  console.log("the page check took too long");
  browser.kill();
  process.exit(1);
}, 240000).unref();
browser.on("exit", (code) => console.log(`browser exited: ${code}`));

/** How many colours an 8-bit PNG from the browser holds. */
function colours(png) {
  let width = 0, channels = 4;
  const data = [];
  for (let at = 8; at < png.length; ) {
    const length = png.readUInt32BE(at);
    const type = png.toString("latin1", at + 4, at + 8);
    const body = png.subarray(at + 8, at + 8 + length);
    if (type === "IHDR") {
      width = body.readUInt32BE(0);
      channels = body[9] === 6 ? 4 : 3;
    }
    if (type === "IDAT") data.push(body);
    at += length + 12;
  }
  const raw = inflateSync(Buffer.concat(data));
  const stride = width * channels;
  let above = Buffer.alloc(stride);
  const seen = new Set();
  for (let at = 0; at + stride < raw.length; at += stride + 1) {
    const filter = raw[at];
    const row = Buffer.from(raw.subarray(at + 1, at + 1 + stride));
    for (let i = 0; i < stride; i++) {
      const left = i >= channels ? row[i - channels] : 0;
      const up = above[i];
      const corner = i >= channels ? above[i - channels] : 0;
      let add = 0;
      if (filter === 1) add = left;
      else if (filter === 2) add = up;
      else if (filter === 3) add = (left + up) >> 1;
      else if (filter === 4) {
        const p = left + up - corner;
        const a = Math.abs(p - left), b = Math.abs(p - up), c = Math.abs(p - corner);
        add = a <= b && a <= c ? left : b <= c ? up : corner;
      }
      row[i] = (row[i] + add) & 255;
    }
    for (let i = 0; i < stride; i += channels) seen.add(row.readUIntBE(i, 3));
    above = row;
  }
  return seen.size;
}

try {
  let port;
  for (let i = 0; i < 120 && !port; i++) {
    await sleep(500);
    try {
      port = readFileSync(join(profile, "DevToolsActivePort"), "utf8").split("\n")[0];
    } catch {}
  }
  if (!port) throw new Error("the browser did not start");
  step("browser started");
  const targets = await within(
    "page list",
    fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json()),
  );
  const socket = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
  await within(
    "debugging connection",
    new Promise((done, fail) => {
      socket.onopen = done;
      socket.onerror = () => fail(new Error("no debugging connection"));
    }),
  );
  step("connected");
  let next = 0;
  const waiting = new Map();
  const problems = [];
  // What the page does, for a run that fails. The first part of each path is
  // the console's secret entry, so it is left out.
  const paths = new Map();
  let crashed = false;
  const short = (url) => new URL(url).pathname.replace(/^\/[^/]+/, "");
  const at = () => `${(process.uptime() | 0)}s`;
  const trace = ({ method, params }) => {
    if (method === "Network.requestWillBeSent") paths.set(params.requestId, short(params.request.url));
    const path = () => paths.get(params.requestId);
    if (method === "Network.requestWillBeSent") console.log(`${at()} request ${path()}`);
    if (method === "Network.responseReceived") console.log(`${at()} answer ${path()} ${params.response.status}`);
    if (method === "Network.loadingFinished") console.log(`${at()} finished ${path()}`);
    if (method === "Network.loadingFailed") console.log(`${at()} failed ${path()} ${params.errorText}`);
    if (method === "Runtime.consoleAPICalled") {
      console.log(`${at()} console ${params.type}: ${params.args.map((a) => a.value ?? a.description).join(" ").slice(0, 300)}`);
    }
    if (method === "Page.javascriptDialogOpening") console.log(`${at()} dialog: ${params.message}`);
    if (method === "Inspector.targetCrashed") {
      crashed = true;
      console.log(`${at()} the page crashed`);
    }
    if (method === "Log.entryAdded") console.log(`${at()} log ${params.entry.level}: ${params.entry.text.slice(0, 300)}`);
  };
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (message.id) waiting.get(message.id)?.(message);
    trace(message);
    if (message.method === "Runtime.exceptionThrown") {
      problems.push(message.params.exceptionDetails.exception?.description ?? "exception");
    }
    if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
      problems.push(message.params.args.map((a) => a.value ?? a.description).join(" "));
    }
  };
  const call = (method, params = {}) =>
    within(
      method,
      new Promise((done, fail) => {
        const id = ++next;
        waiting.set(id, (m) => (m.error ? fail(new Error(m.error.message)) : done(m.result)));
        socket.send(JSON.stringify({ id, method, params }));
      }),
    );
  await call("Runtime.enable");
  await call("Page.enable");
  await call("Network.enable");
  await call("Log.enable");

  const outside = await call("Page.navigate", { url: "http://example.com/" });
  console.log(`outside address: ${outside.errorText ?? "REACHED"}`);
  if (!outside.errorText) throw new Error("the browser reached another computer");

  await call("Page.navigate", { url: link });
  step("page opened");
  const wait = Number(process.env.PF_WAIT ?? 45);
  for (let i = 0; i < wait && !crashed; i++) await sleep(1000);
  if (crashed) throw new Error("the page crashed while drawing");
  const page = await call("Runtime.evaluate", {
    returnByValue: true,
    expression: `JSON.stringify({
      at: location.pathname.replace(/^\\/[^/]+/, ""),
      canvases: document.querySelectorAll("canvas").length,
      text: document.body.innerText.slice(0, 300),
      agent: navigator.userAgent,
      webgl2: !!document.createElement("canvas").getContext("webgl2"),
    })`,
  });
  console.log(`page: ${page.result.value}`);
  const shot = Buffer.from((await call("Page.captureScreenshot")).data, "base64");
  const count = colours(shot);
  if (process.env.PF_SCREENSHOT) writeFileSync(process.env.PF_SCREENSHOT, shot);
  console.log(`screenshot: ${shot.length} bytes, ${count} colours`);
  for (const problem of problems.slice(0, 20)) console.log(`page error: ${problem}`);
  const state = JSON.parse(page.result.value);
  if (state.canvases === 0 || count < 50) throw new Error("the interface was not drawn");
  console.log("the interface is drawn");
  socket.close();
} catch (error) {
  // Why the browser gave up, where it says.
  try {
    const lines = readFileSync(join(profile, "browser.log"), "utf8").split("\n");
    for (const line of lines.filter((l) => /FATAL|Check failed|ERROR/.test(l)).slice(-12)) {
      console.log(`browser log: ${line.slice(0, 400)}`);
    }
  } catch {}
  throw error;
} finally {
  browser.kill();
  await sleep(2000);
  try {
    rmSync(profile, { recursive: true, force: true });
  } catch {}
}
