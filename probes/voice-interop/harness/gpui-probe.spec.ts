// E2EE voice interop: the current OwnCord web client (Chromium, livekit-client
// E2EE worker, the app's own key exchange) and the livekit =0.13.0 Rust probe
// in one voice channel of a real OwnCord server with a real LiveKit SFU.
//
// Runs inside an OwnCord checkout: harness/run.sh copies this file to
// Client/tests/e2e/gpui-probe/ and reuses OwnCord's fullstack fixtures
// (tests/e2e/fullstack/fixtures.ts, tests/e2e/support/*), which are
// J3vb/OwnCord code (AGPL-3.0) and are imported, not copied.
//
// Requires OWNCORD_E2E_LIVEKIT_BINARY and OWNCORD_GPUI_PROBE (probe binary).
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { connect } from "node:tls";
import type { Page } from "@playwright/test";
import { test, expect } from "../fullstack/fixtures";
import { startTestServer, TEST_PASSWORD, type TestServer } from "../support/server";
import { joinVoice, mediaStats, setPrefs } from "../support/media";

/** A steady tone is not speech: with the app's input gate and browser
 *  processing on, the probe would hear silence. Same switches as
 *  fullstack/voice-click.spec.ts. */
const PLAIN_MIC = {
  echoCancellation: false,
  noiseSuppression: false,
  autoGainControl: false,
  enhancedNoiseSuppression: false,
  autoInputSensitivity: false,
  voiceSensitivity: 100,
};

test.use({ media: true });
test.setTimeout(150_000);

const probeBinary = process.env.OWNCORD_GPUI_PROBE;
test.skip(!probeBinary || !process.env.OWNCORD_E2E_LIVEKIT_BINARY, "needs the probe and LiveKit");

type Line = { event: string } & Record<string, unknown>;

/** Run the probe; resolves with its JSON lines and exit code. */
function runProbe(server: TestServer, user: string, extra: string[]) {
  const lines: Line[] = [];
  const waiters: Array<{
    event: string;
    resolve: (l: Line) => void;
    reject: (e: Error) => void;
  }> = [];
  const child = spawn(
    probeBinary!,
    ["--server", server.origin, "--user", user, "--channel", "voice-one", ...extra],
    { env: { ...process.env, OWNCORD_PROBE_PASSWORD: TEST_PASSWORD, RUST_LOG: "warn" } },
  );
  let buf = "";
  let stderr = "";
  child.stderr.on("data", (d: Buffer) => (stderr += d.toString()));
  child.stdout.on("data", (d: Buffer) => {
    buf += d.toString();
    const parts = buf.split("\n");
    buf = parts.pop() ?? "";
    for (const part of parts) {
      if (!part.startsWith("{")) continue;
      const line = JSON.parse(part) as Line;
      lines.push(line);
      console.log(`[probe ${user}] ${part}`);
      for (const w of waiters.filter((w) => w.event === line.event)) w.resolve(line);
    }
  });
  let exited = false;
  const done = new Promise<{ code: number | null; lines: Line[]; stderr: string }>((resolve) =>
    child.on("exit", (code) => {
      exited = true;
      for (const w of waiters)
        w.reject(new Error(`probe exited ${code} before "${w.event}": ${stderr.slice(-2000)}`));
      resolve({ code, lines, stderr });
    }),
  );
  const next = (event: string) =>
    new Promise<Line>((resolve, reject) => {
      const seen = lines.find((l) => l.event === event);
      if (seen) resolve(seen);
      else if (exited) reject(new Error(`probe exited before "${event}": ${stderr.slice(-2000)}`));
      else waiters.push({ event, resolve, reject });
    });
  return { child, done, next };
}

/** Collect the web client's E2EE complaints (decrypt failures, key errors). */
function watchKeyErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (msg) => {
    const text = msg.text();
    if (
      (msg.type() === "error" || msg.type() === "warning") &&
      /E2EE|decrypt|encryption|InvalidKey|MissingKey/i.test(text)
    )
      errors.push(`${msg.type()}: ${text}`);
  });
  return errors;
}

/** Decoded inbound audio energy gained over `ms` (WebRTC totalAudioEnergy). */
async function energyOver(page: Page, ms: number): Promise<{ energy: number; samples: number }> {
  const a = await mediaStats(page);
  await page.waitForTimeout(ms);
  const b = await mediaStats(page);
  return { energy: b.audioEnergy - a.audioEnergy, samples: b.audioSamples - a.audioSamples };
}

async function addUser(server: TestServer, username: string) {
  const invite = await server.api("/api/v1/invites", { max_uses: 1 }, server.owner!.token);
  await server.api("/api/v1/auth/register", {
    username,
    password: TEST_PASSWORD,
    invite_code: invite.code,
  });
}

test("web client is the key holder; the Rust probe joins and both hear each other", async ({
  server,
  alice,
}) => {
  const keyErrors = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await addUser(server, "probe");
  await joinVoice(alice); // alice, user 1: the lowest id, so the key holder
  const probe = runProbe(server, "probe", ["--secs", "20", "--expect-peers", "1"]);
  await probe.next("livekit_connected");
  // The web client decodes the probe's encrypted tone.
  await expect
    .poll(async () => (await energyOver(alice, 2_000)).energy, { timeout: 30_000 })
    .toBeGreaterThan(0.01);
  const window = await energyOver(alice, 5_000);
  console.log(`[web alice] decoded energy over 5 s: ${JSON.stringify(window)}`);
  const result = await probe.done;
  const summary = result.lines.find((l) => l.event === "summary");
  console.log(`[probe summary] ${JSON.stringify(summary)}`);
  console.log(`[web alice] E2EE console complaints: ${JSON.stringify(keyErrors)}`);
  expect(result.code, result.stderr.slice(-2000)).toBe(0);
  expect(summary?.pass).toBe(true);
  expect(summary?.offers_applied).toBeGreaterThan(0);
  expect(window.energy).toBeGreaterThan(0.01);
  expect(keyErrors).toEqual([]);
});

test("the Rust probe is the key holder and rotates in key slots; the web client hears it throughout", async ({
  server,
  bob,
}) => {
  const keyErrors = watchKeyErrors(bob);
  await setPrefs(bob, PLAIN_MIC);
  // The probe signs in as alice (user 1), so it is the key holder; it rotates
  // every 6 s, staged in the other key slot because bob announces key_slots.
  const probe = runProbe(server, "alice", [
    "--secs",
    "30",
    "--expect-peers",
    "1",
    "--rotate-secs",
    "6",
  ]);
  await probe.next("livekit_connected");
  await joinVoice(bob);
  await expect
    .poll(async () => (await energyOver(bob, 2_000)).energy, { timeout: 30_000 })
    .toBeGreaterThan(0.01);
  // Two rotations later the web client must still decode every window.
  await probe.next("rotate");
  const windows: number[] = [];
  for (let i = 0; i < 6; i++) windows.push((await energyOver(bob, 2_000)).energy);
  console.log(`[web bob] decoded energy per 2 s after rotations: ${JSON.stringify(windows)}`);
  const result = await probe.done;
  const summary = result.lines.find((l) => l.event === "summary");
  console.log(`[probe summary] ${JSON.stringify(summary)}`);
  console.log(`[web bob] E2EE console complaints: ${JSON.stringify(keyErrors)}`);
  expect(result.code, result.stderr.slice(-2000)).toBe(0);
  expect(summary?.pass).toBe(true);
  expect(summary?.offers_sent).toBeGreaterThan(1);
  expect(summary?.rotations).toBeGreaterThan(1);
  for (const e of windows) expect(e).toBeGreaterThan(0.001);
  expect(keyErrors).toEqual([]);
});

test("negative control: a probe with the wrong frame key is not heard and hears nothing", async ({
  server,
  alice,
}) => {
  await setPrefs(alice, PLAIN_MIC);
  await addUser(server, "probe");
  await joinVoice(alice);
  const probe = runProbe(server, "probe", ["--secs", "15", "--wrong-frame-key"]);
  await probe.next("livekit_connected");
  await alice.waitForTimeout(4_000);
  const window = await energyOver(alice, 5_000);
  console.log(`[web alice] decoded energy over 5 s with a wrong key: ${JSON.stringify(window)}`);
  const result = await probe.done;
  const summary = result.lines.find((l) => l.event === "summary");
  console.log(`[probe summary] ${JSON.stringify(summary)}`);
  // The exchange itself still works: the offer unwrapped and applied.
  expect(summary?.offers_applied).toBeGreaterThan(0);
  // But no media decrypts: the probe fails and hears only silence from its
  // subscribed peer (livekit 0.13 raises no frame-cryptor error for it, see
  // docs/gotchas.md), and the web client decodes no energy from the probe.
  expect(result.code).toBe(1);
  expect(summary?.pass).toBe(false);
  expect(summary?.peers_heard).toBe(0);
  expect((summary?.silent_peers as string[]).length).toBe(1);
  expect(window.energy).toBeLessThan(0.001);
});

/** SHA-256 of the server's leaf certificate, colon hex (the probe's --pin). */
function leafPin(port: number): Promise<string> {
  return new Promise((resolve, reject) => {
    const socket = connect({ host: "127.0.0.1", port, rejectUnauthorized: false }, () => {
      const der = socket.getPeerCertificate().raw;
      socket.end();
      resolve(createHash("sha256").update(der).digest("hex").match(/../g)!.join(":"));
    });
    socket.on("error", reject);
  });
}

test("two probes over a self-signed server: pinned TLS for REST, WS and LiveKit via /livekit", async () => {
  const server = await startTestServer({ tls: true, livekit: true });
  try {
    const pin = await leafPin(server.port);
    const tls = ["--pin", pin, "--via-proxy", "--secs", "15", "--expect-peers", "1"];
    // alice (user 1) is the key holder, bob joins and gets the offer.
    const holder = runProbe(server, "alice", tls);
    await holder.next("livekit_connected");
    const joiner = runProbe(server, "bob", tls);
    const [a, b] = await Promise.all([holder.done, joiner.done]);
    for (const r of [a, b]) {
      const summary = r.lines.find((l) => l.event === "summary");
      console.log(`[probe summary] ${JSON.stringify(summary)}`);
      const connecting = r.lines.find((l) => l.event === "livekit_connecting");
      expect(String(connecting?.url)).toMatch(/^wss:\/\/127\.0\.0\.1:\d+\/livekit$/);
      expect(r.code, r.stderr.slice(-2000)).toBe(0);
      expect(summary?.pass).toBe(true);
    }
  } finally {
    await server.close();
  }
});
