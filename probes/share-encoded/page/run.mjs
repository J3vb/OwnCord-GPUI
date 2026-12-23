// Runs one case: a media server, the probe's sender, and two viewers (the web
// client's livekit-client in Chromium, and the Rust SDK). Prints one JSON line.
// node run.mjs <case name> <file.h264> <start code bytes> [pictures a second while still]
// With ONLY_LATE=1 nobody watches for the first 8 seconds.
// Needs LIVEKIT_SERVER, PROBE_BIN, LIVEKIT_CLIENT_DIST and playwright.
import { createHmac } from "node:crypto";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";

const { chromium } = createRequire(import.meta.url)("playwright");
const [name, file, code, still] = process.argv.slice(2);
const { LIVEKIT_SERVER, PROBE_BIN, LIVEKIT_CLIENT_DIST } = process.env;
const port = 7000 + (process.pid % 900) * 4;
const secret = "probe-secret-probe-secret-probe-secret";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const b64 = (v) => Buffer.from(v).toString("base64url");
const token = (identity) => {
  const now = Math.floor(Date.now() / 1000);
  const body = `${b64('{"alg":"HS256","typ":"JWT"}')}.${b64(
    JSON.stringify({ iss: "probe", sub: identity, nbf: now - 5, exp: now + 600, video: { room: "r", roomJoin: true } }),
  )}`;
  return `${body}.${createHmac("sha256", secret).update(body).digest("base64url")}`;
};
const config = `port: ${port}
bind_addresses: ["127.0.0.1"]
rtc: { tcp_port: ${port + 1}, udp_port: ${port + 2}, use_external_ip: false, node_ip: 127.0.0.1, enable_loopback_candidate: true }
keys: { probe: ${secret} }
logging: { level: warn }`;
const server = spawn(LIVEKIT_SERVER, ["--config-body", config], { stdio: ["ignore", "ignore", "inherit"] });
process.on("exit", () => server.kill());
const url = `ws://127.0.0.1:${port}`;
const probe = (...args) => {
  const child = spawn(PROBE_BIN, args, { stdio: ["ignore", "pipe", "inherit"] });
  const lines = [];
  child.stdout.on("data", (d) => lines.push(...String(d).trim().split("\n").filter((l) => l.startsWith("{")).map(JSON.parse)));
  return { lines, done: new Promise((r) => child.on("close", r)) };
};
const page = `<!doctype html><video id=v autoplay muted playsinline width=960></video><script type=module>
import { Room, RoomEvent, ExternalE2EEKeyProvider } from "/livekit-client.esm.mjs";
window.watch = async (url, token, seconds) => {
  const keys = new ExternalE2EEKeyProvider({ ratchetWindowSize: 0, failureTolerance: -1 });
  const room = new Room({ e2ee: { keyProvider: keys, worker: new Worker("/livekit-client.e2ee.worker.mjs", { type: "module" }) } });
  const errors = {}; let track, first = null; const start = performance.now();
  room.on(RoomEvent.EncryptionError, (e) => { errors[e.message] = (errors[e.message] ?? 0) + 1; });
  room.on(RoomEvent.TrackSubscribed, (t) => { if (t.kind === "video") { track = t; t.attach(v);
    v.requestVideoFrameCallback(() => { first = (performance.now() - start) / 1000; }); } });
  await keys.setKey("cHJvYmUta2V5LXByb2JlLWtleS1wcm9iZS1rZXktMDE=");
  await room.setE2EEEnabled(true);
  await room.connect(url, token);
  await new Promise((r) => setTimeout(r, seconds * 1000));
  let s = {}; const report = await track?.receiver?.getStats();
  report?.forEach((r) => { if (r.type === "inbound-rtp") s = r; });
  const q = v.getVideoPlaybackQuality();
  return { event: "watched", by: "livekit-client", first_at_s: first, size: [v.videoWidth, v.videoHeight], received: s.framesReceived,
    decoded: s.framesDecoded, keyframes: s.keyFramesDecoded, dropped: s.framesDropped, freezes: s.freezeCount, pli: s.pliCount, decoder: s.decoderImplementation, shown: q.totalVideoFrames, errors };
};</script>`;
const web = createServer((q, r) => {
  if (q.url === "/") return r.setHeader("content-type", "text/html").end(page);
  if (!q.url.endsWith(".mjs")) return r.writeHead(404).end();
  r.setHeader("content-type", "text/javascript").end(readFileSync(`${LIVEKIT_CLIENT_DIST}${q.url}`));
}).listen(port + 3, "127.0.0.1");
const browser = await chromium.launch({ channel: "chromium" });
const viewer = async (who, seconds) => {
  const tab = await browser.newPage();
  await tab.goto(`http://127.0.0.1:${port + 3}/`);
  await tab.waitForFunction("window.watch");
  const result = await tab.evaluate(([u, t, s]) => window.watch(u, t, s), [url, token(who), seconds]);
  if (process.env.SHOT) await tab.locator("video").screenshot({ path: process.env.SHOT });
  return { who, ...result };
};
try {
  await sleep(1500);
  const seconds = still ? 26 : 16;
  const sender = probe("send", url, token("sender"), file, code, String(seconds), ...(still ? ["6", "12", still] : []));
  await sleep(1500);
  const alone = process.env.ONLY_LATE;
  const rust = alone ? { lines: [] } : probe("watch", url, token("rust"), "11");
  const early = alone ? null : viewer("web, from the start", 11);
  await sleep(6500);
  const late = viewer("web, joined late", still ? 17 : 6);
  const web = [await early, await late].filter(Boolean);
  await Promise.all([rust.done, sender.done]);
  console.log(JSON.stringify({ case: name, sender: sender.lines, viewers: [...web, ...rust.lines] }, null, 1));
} finally {
  await browser.close();
  web.close();
  server.kill();
}
