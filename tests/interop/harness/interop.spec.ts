// Voice interop: the REAL OwnCord-GPUI client stack (session, voice
// orchestrator, LiveKitEngine, E2EE key exchange, pinned signalling) in the
// `interop_peer` program, and the current OwnCord web client (Chromium,
// livekit-client E2EE worker), in voice channels of a real OwnCord server
// with a real LiveKit SFU. Both sides send a known, different tone and must
// hear the other's: a call counts only when the tone arrives decoded.
//
// Runs inside an OwnCord checkout: harness/run.sh copies this file to
// Client/tests/e2e/interop/ and reuses OwnCord's fullstack fixtures
// (tests/e2e/fullstack/fixtures.ts, tests/e2e/support/*), which are
// J3vb/OwnCord code (AGPL-3.0) and are imported, not copied.
//
// Requires OWNCORD_E2E_LIVEKIT_BINARY and OWNCORD_INTEROP_PEER (the program).
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import fsp from "node:fs/promises";
import { networkInterfaces } from "node:os";
import { syncBuiltinESMExports } from "node:module";
import { connect } from "node:tls";
import type { Page } from "@playwright/test";
import { test, expect } from "../fullstack/fixtures";
import { startTestServer, TEST_PASSWORD, type TestServer } from "../support/server";
import { openCall, startShare, watchCamera } from "../support/fullstackCall";
import { joinVoice, mediaStats, setPrefs } from "../support/media";

/** What the web client's fake microphone plays (playwright.config.interop.ts). */
const WEB_HZ = 660;
/** What the Rust side's synthetic microphone plays. */
const OURS_HZ = 440;
/** A steady tone is not speech: with the app's input gate and browser
 *  processing on, the peer would hear silence. Same switches as
 *  fullstack/voice-click.spec.ts. */
const PLAIN_MIC = {
  echoCancellation: false,
  noiseSuppression: false,
  autoGainControl: false,
  enhancedNoiseSuppression: false,
  autoInputSensitivity: false,
  voiceSensitivity: 100,
};

/** The address LiveKit offers its media on. libwebrtc on Windows gathers on
 *  the Ethernet adapter only and cannot send from it to 127.0.0.1, so the
 *  fixture's loopback-only media address leaves our peer without a reachable
 *  pair (G-368). `OWNCORD_INTEROP_RTC_IP` sets it, Windows defaults to the
 *  first non-loopback IPv4 address, Linux keeps the fixture's loopback. */
function rtcAddress(): string | undefined {
  const set = process.env.OWNCORD_INTEROP_RTC_IP;
  if (set) return set;
  if (process.platform !== "win32") return undefined;
  // Not loopback, not link-local; an adapter with a default route is not
  // told apart (the runner has one adapter).
  return Object.values(networkInterfaces())
    .flat()
    .find((i) => i && i.family === "IPv4" && !i.internal && !i.address.startsWith("169.254."))
    ?.address;
}

/** The fixture writes `livekit.yaml` with a loopback media address and has
 *  no setting for another; while installed, this swaps the address in the
 *  text it writes, so Chrome and our peer both reach the SFU on the
 *  machine's own address. The signalling listener stays on loopback. */
const originalWriteFile = fsp.writeFile;
function useRtcAddress(ip: string) {
  fsp.writeFile = (async (file: any, data: any, ...rest: any[]) => {
    if (typeof file === "string" && /livekit\.yaml$/.test(file) && typeof data === "string") {
      const swapped = data
        .replace(/node_ip: 127\.0\.0\.1/, `node_ip: ${ip}`)
        .replace(/includes: \[127\.0\.0\.1\/32\]/, `includes: [${ip}/32]`);
      if (swapped === data) throw new Error("livekit.yaml has no loopback media address to swap");
      data = swapped;
    }
    return (originalWriteFile as any)(file, data, ...rest);
  }) as typeof fsp.writeFile;
  syncBuiltinESMExports();
}
function restoreWriteFile() {
  fsp.writeFile = originalWriteFile;
  syncBuiltinESMExports();
}
const rtcIp = rtcAddress();
test.beforeAll(() => {
  if (rtcIp) useRtcAddress(rtcIp);
});
test.afterAll(() => restoreWriteFile());

test.use({ media: true });
test.setTimeout(240_000);

const peerBinary = process.env.OWNCORD_INTEROP_PEER;
const missing = !peerBinary || !process.env.OWNCORD_E2E_LIVEKIT_BINARY;
// A run that cannot start the peer or LiveKit is a failure in CI, never a skip.
if (missing && process.env.CI)
  throw new Error("OWNCORD_INTEROP_PEER and OWNCORD_E2E_LIVEKIT_BINARY are required in CI");
test.skip(missing, "needs the peer and LiveKit");

type Line = { event: string } & Record<string, any>;

/** Every peer a test started: stopped after the test, whatever happened. */
const running: Array<{ stop: () => Promise<unknown> }> = [];
/** The server logs of the peers' servers, printed with a failed case. */
const logs = new Set<() => string>();
/** Each watched page's console, printed with a failed case. */
const consoles = new Map<string, string[]>();
test.afterEach(async ({}, testInfo) => {
  const peers = running.splice(0);
  const results = await Promise.all(peers.map((p) => p.stop()));
  // A failed case prints each peer's log, so a CI job log is enough to read
  // what the engine and the SDK did (artifacts are not always reachable).
  const failed = testInfo.status !== testInfo.expectedStatus;
  if (failed)
    for (const log of logs)
      console.log(`---- server log (last 150 lines) ----\n${log().split("\n").slice(-150).join("\n")}\n---- end ----`);
  logs.clear();
  if (failed) {
    for (const [name, lines] of consoles)
      console.log(`---- ${name} console (last 120 lines) ----\n${lines.slice(-120).join("\n")}\n---- end ----`);
    peers.forEach((p, i) => {
      const tail = p.stderrText().split("\n").slice(-200).join("\n");
      console.log(`---- peer ${p.user} log (last 200 lines, exit ${results[i].code}) ----\n${tail}\n---- end ----`);
    });
  }
  consoles.clear();
});

/** The peer's log filter: the engine, the transport and the SDK in detail. */
const PEER_LOG =
  "info,owncord_voice=debug,owncord_transport=debug,livekit=debug,livekit_api=debug,libwebrtc=info";

/** The `interop_peer` program: lines out, commands in. */
function runPeer(
  server: { origin: string; log?: () => string },
  user: string,
  opts: { tone: number; expect: number; pin?: string; makesVideo?: boolean },
) {
  const lines: Line[] = [];
  const waiters: Array<{
    match: (l: Line) => boolean;
    what: string;
    resolve: (l: Line) => void;
    reject: (e: Error) => void;
  }> = [];
  const child = spawn(
    peerBinary!,
    [
      "--server",
      server.origin,
      "--user",
      user,
      "--channel",
      "voice-one",
      "--tone-hz",
      String(opts.tone),
      "--expect-hz",
      String(opts.expect),
      ...(opts.pin ? ["--pin", opts.pin] : []),
      ...(opts.makesVideo ? ["--makes-video"] : []),
    ],
    { env: { ...process.env, OWNCORD_INTEROP_PASSWORD: TEST_PASSWORD, RUST_LOG: process.env.OWNCORD_INTEROP_RUST_LOG ?? PEER_LOG } },
  );
  let buf = "";
  let stderr = "";
  child.stderr.on("data", (d: Buffer) => {
    stderr += d.toString();
    // Only the tail is ever read: keep about the last 2000 lines.
    if (stderr.length > 400_000) stderr = stderr.slice(-300_000);
  });
  child.stdout.on("data", (d: Buffer) => {
    buf += d.toString();
    const parts = buf.split("\n");
    buf = parts.pop() ?? "";
    for (const part of parts) {
      if (!part.startsWith("{")) continue;
      const line = JSON.parse(part) as Line;
      lines.push(line);
      console.log(`[peer ${user}] ${part}`);
      for (const w of waiters.filter((w) => w.match(line))) w.resolve(line);
    }
  });
  let exited = false;
  const done = new Promise<{ code: number | null; stderr: string }>((resolve) =>
    child.on("exit", (code) => {
      exited = true;
      for (const w of waiters)
        w.reject(new Error(`peer ${user} exited ${code} before ${w.what}: ${stderr.slice(-2000)}`));
      resolve({ code, stderr });
    }),
  );
  /** The next line (or an earlier one) with `event` and, if given, `where`. */
  const next = (event: string, where: (l: Line) => boolean = () => true, timeoutMs = 60_000) =>
    new Promise<Line>((resolve, reject) => {
      const match = (l: Line) => l.event === event && where(l);
      const seen = lines.find(match);
      if (seen) return resolve(seen);
      if (exited) return reject(new Error(`peer ${user} exited before ${event}: ${stderr.slice(-2000)}`));
      const timer = setTimeout(
        () => reject(new Error(`peer ${user}: no ${event} in ${timeoutMs} ms`)),
        timeoutMs,
      );
      waiters.push({
        match,
        what: event,
        resolve: (l) => (clearTimeout(timer), resolve(l)),
        reject: (e) => (clearTimeout(timer), reject(e)),
      });
    });
  child.stdin.on("error", () => undefined); // the peer may exit first
  const send = (cmd: string) => {
    if (!exited) child.stdin.write(`${cmd}\n`);
  };
  /** A fresh report of what the peer heard and what its engine said. */
  const report = async (): Promise<Line> => {
    const before = lines.filter((l) => l.event === "report").length;
    send("report");
    return next("report", (l) => lines.filter((x) => x.event === "report").indexOf(l) >= before);
  };
  /** Asks the peer to leave and exit; killed when it takes longer than `ms`. */
  const quit = async (ms = 8_000) => {
    if (!exited) send("quit");
    let timer: NodeJS.Timeout | undefined;
    const late = new Promise<null>((r) => (timer = setTimeout(() => r(null), ms)));
    const result = await Promise.race([done, late]);
    clearTimeout(timer);
    if (result === null) {
      child.kill();
      return { code: null as number | null, stderr: "killed after the quit timeout" };
    }
    return result;
  };
  /** The engine reached a secured connection (the key is in use). */
  const secured = (after = 0) =>
    next("engine_state", (l) => /Connected \{ secured: true \}/.test(l.text) && lines.indexOf(l) >= after);
  if (server.log) logs.add(server.log);
  const peer = { user, stderrText: () => stderr, lines, send, next, report, quit, secured, done, stop: quit };
  running.push(peer);
  return peer;
}
type Peer = ReturnType<typeof runPeer>;

/** The web client's notice that a user's key is new: expected for the one
 *  account that moves a call between devices, since each device has its own
 *  key. */
const NEW_DEVICE = /new device key — accepted and pinned|peer public key changed/;

/** What a page's console said about E2EE. With `movedUser`, the new-device
 *  notices about that user's key are `notices`, not complaints: they are the
 *  expected sign of the move. Every other E2EE, decrypt or key message is an
 *  error. */
function watchKeyErrors(page: Page, movedUser?: number) {
  const all: string[] = [];
  const out = { errors: [] as string[], notices: [] as string[], console: all };
  consoles.set(`web page ${consoles.size + 1}`, all);
  page.on("console", (msg) => {
    const text = msg.text();
    all.push(`${msg.type()} ${text.slice(0, 400)}`);
    if (all.length > 600) all.shift();
    if (
      (msg.type() !== "error" && msg.type() !== "warning") ||
      !/E2EE|decrypt|encryption|InvalidKey|MissingKey/i.test(text)
    )
      return;
    if (
      movedUser !== undefined &&
      NEW_DEVICE.test(text) &&
      new RegExp(`userId: ${movedUser}\\b`).test(text)
    )
      out.notices.push(text);
    else out.errors.push(`${msg.type()}: ${text}`);
  });
  return out;
}

/** The web page's frame encryption is on: the E2EE worker got keys and
 *  decode transforms, and never had encryption switched off. */
async function expectWebEncrypted(page: Page) {
  const e2ee = await page.evaluate(() => {
    const m = (window as any).__ocMedia;
    return {
      keys: m.keyMessages as number,
      decoders: m.decodeTransforms as number,
      plaintext: m.plaintextEnables as number,
    };
  });
  expect(e2ee.keys, "the E2EE worker received no key").toBeGreaterThan(0);
  expect(e2ee.decoders, "no inbound track has a decode transform").toBeGreaterThan(0);
  expect(e2ee.plaintext, "encryption was switched off").toBe(0);
}

/** Decoded inbound audio energy gained over `ms` (WebRTC totalAudioEnergy). */
async function energyOver(page: Page, ms: number): Promise<{ energy: number; samples: number }> {
  const a = await mediaStats(page);
  await page.waitForTimeout(ms);
  const b = await mediaStats(page);
  return { energy: b.audioEnergy - a.audioEnergy, samples: b.audioSamples - a.audioSamples };
}

type WebTone = { hz: number; rms: number; share: number };

/** The dominant frequency, level and the share of the 100 Hz to 4 kHz power
 *  that lies within 15 Hz of `want`, for every live inbound audio track of
 *  the page (what the web client's own peer connections decoded), through a
 *  Web Audio analyser averaged over `ms`. */
async function webTones(page: Page, want: number, ms = 1500): Promise<WebTone[]> {
  return page.evaluate(
    async ({ ms, want }) => {
      const media = (window as any).__ocMedia;
      const tracks: MediaStreamTrack[] = media.peers
        .filter((p: RTCPeerConnection) => p.connectionState !== "closed")
        .flatMap((p: RTCPeerConnection) => p.getReceivers().map((r) => r.track))
        .filter((t: MediaStreamTrack) => t.kind === "audio" && t.readyState === "live");
      const ctx = new AudioContext();
      await ctx.resume();
      const probes = tracks.map((track) => {
        const stream = new MediaStream([track]);
        const analyser = ctx.createAnalyser();
        analyser.fftSize = 16384;
        analyser.smoothingTimeConstant = 0;
        ctx.createMediaStreamSource(stream).connect(analyser);
        return { analyser, power: new Float64Array(analyser.frequencyBinCount), rounds: 0 };
      });
      const end = performance.now() + ms;
      while (performance.now() < end) {
        await new Promise((r) => setTimeout(r, 100));
        for (const p of probes) {
          const db = new Float32Array(p.analyser.frequencyBinCount);
          p.analyser.getFloatFrequencyData(db);
          db.forEach((v, i) => (p.power[i] += Number.isFinite(v) ? 10 ** (v / 10) : 0));
          p.rounds++;
        }
      }
      const out = probes.map((p) => {
        const time = new Float32Array(p.analyser.fftSize);
        p.analyser.getFloatTimeDomainData(time);
        const rms = Math.sqrt(time.reduce((s, v) => s + v * v, 0) / time.length) * 32768;
        const binHz = ctx.sampleRate / p.analyser.fftSize;
        let best = 0;
        let band = 0;
        let near = 0;
        for (let i = Math.ceil(100 / binHz); i < Math.floor(4000 / binHz); i++) {
          if (p.power[i] > p.power[best]) best = i;
          band += p.power[i];
          if (Math.abs(i * binHz - want) <= 15) near += p.power[i];
        }
        return {
          hz: p.rounds > 0 && p.power[best] > 0 ? best * binHz : 0,
          rms,
          share: band > 0 ? near / band : 0,
        };
      });
      await ctx.close();
      return out;
    },
    { ms, want },
  );
}

const near = (hz: number, want: number) => Math.abs(hz - want) <= 15;

/** A track carries a clean `want` Hz tone: loud, at the frequency, and most
 *  of the power there (noise from frames that did not decrypt has none). */
const clean = (t: WebTone, want: number) => near(t.hz, want) && t.rms > 100 && t.share > 0.5;

/** Waits until some live inbound track of `page` carries `want` Hz cleanly on
 *  three polls in a row. */
async function expectWebHears(page: Page, want: number, timeout = 60_000) {
  let last: WebTone[] = [];
  let streak = 0;
  await expect
    .poll(
      async () => {
        last = await webTones(page, want);
        streak = last.some((t) => clean(t, want)) ? streak + 1 : 0;
        return streak >= 3;
      },
      {
        timeout,
        intervals: [250],
        message: `the web client never decoded a clean ${want} Hz tone; saw ${JSON.stringify(last)}`,
      },
    )
    .toBe(true);
}

/** What the peer heard from `user` in its last second. */
function heardFrom(report: Line, user: number) {
  return (report.heard as any[]).find((h) => h.user === user);
}

/** The shortest analysis window worth judging: half a second of audio. A
 *  report taken as audio starts measures a few milliseconds, whose frequency
 *  resolution is far too coarse. */
const FULL_WINDOW = 24_000;

/** Whether `report` shows `from`'s tone: a full window, loud enough, at the
 *  right frequency, most of the power there, and the audio came from tracks
 *  the engine found encrypted (none left unplayed as unencrypted). */
function hearsTone(report: Line, from: number, hz: number): boolean {
  const h = heardFrom(report, from);
  return (
    !!h &&
    h.window_samples >= FULL_WINDOW &&
    h.idle_ms !== null &&
    h.idle_ms < 1500 &&
    h.rms > 500 &&
    Math.abs(h.dominant_hz - hz) <= 10 &&
    h.expected_share > 0.5 &&
    h.encrypted_tracks >= 1 &&
    h.unencrypted_tracks === 0
  );
}

/** Polls the peer's reports until `from`'s tone is heard on three full-window
 *  reports in a row; returns the last. */
async function expectPeerHears(peer: Peer, from: number, hz: number, timeout = 60_000) {
  let report: Line | undefined;
  let streak = 0;
  await expect
    .poll(
      async () => {
        report = await peer.report();
        streak = hearsTone(report, from, hz) ? streak + 1 : 0;
        return streak >= 3;
      },
      {
        timeout,
        intervals: [300],
        message: `the peer never decoded a clean ${hz} Hz tone from user ${from}`,
      },
    )
    .toBe(true);
  return report!;
}

/** No engine error, a secured connection, only trusted peers, nothing played
 *  from an unencrypted track, and no frame cryptor failure after `settledMs`
 *  (the peer's clock, taken when its audio was established: a failure while
 *  keys were still moving, as in a call move, is not judged). */
function expectPeerClean(report: Line, settledMs: number) {
  expect(report.errors, "engine errors").toEqual([]);
  expect(report.secured_connects).toBeGreaterThan(0);
  expect(report.refused_tracks, "an unencrypted track was offered").toBe(0);
  for (const p of report.peers as string[])
    expect(p, "a peer was not trusted").toMatch(/:(Verified|FirstSight|NewDevice)$/);
  const late = (report.e2ee_failures as any[]).filter((f) => f.at_ms > settledMs);
  expect(late, "frame cryptor failures after the audio was established").toEqual([]);
}

async function until(what: string, f: () => Promise<boolean> | boolean, timeout = 30_000) {
  await expect.poll(f, { timeout, message: what }).toBe(true);
}

test("the web client holds the key; our client joins; both hear each other's tone", async ({
  server,
  alice,
}) => {
  const keys = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await joinVoice(alice); // alice, user 1: the lowest id, so the key holder
  const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();

  await expectWebHears(alice, OURS_HZ);
  await expectWebEncrypted(alice);
  expect((await energyOver(alice, 4_000)).energy).toBeGreaterThan(0.01);
  const heard = await expectPeerHears(peer, 1, WEB_HZ);
  const report = await peer.report();
  expectPeerClean(report, heard.now_ms);
  expect(report.frames_sent).toBeGreaterThan(100);
  expect(keys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("our client holds the key; the web client joins; both hear each other's tone", async ({
  server,
  bob,
}) => {
  const keys = watchKeyErrors(bob);
  await setPrefs(bob, PLAIN_MIC);
  // alice (user 1) is the lowest id, so our client is the key holder and
  // offers the key to the web client when it joins.
  const peer = runPeer(server, "alice", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await joinVoice(bob);

  await expectWebHears(bob, OURS_HZ);
  await expectWebEncrypted(bob);
  const heard = await expectPeerHears(peer, 2, WEB_HZ);
  expectPeerClean(await peer.report(), heard.now_ms);
  expect(keys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("the call moves from the web client to ours and still decrypts", async ({
  server,
  alice,
  bob,
}) => {
  // alice (user 1) is the account that moves; her new key is expected news
  // on bob's page only.
  const aliceKeys = watchKeyErrors(alice, 1);
  const bobKeys = watchKeyErrors(bob, 1);
  await setPrefs(alice, PLAIN_MIC);
  await setPrefs(bob, PLAIN_MIC);
  // alice (web) and bob (web) are in the call; alice holds the key.
  await joinVoice(alice);
  await joinVoice(bob);
  await expectWebHears(bob, WEB_HZ);
  await expectWebHears(alice, WEB_HZ);

  // The same account signs in on our client and joins: the call moves.
  const peer = runPeer(server, "alice", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  // The web client left the call: its own log says so. (The voice widget is
  // not asserted: while the client's reconnect attempt overlaps the leave it
  // can stay drawn for a while, G-367.)
  await expect
    .poll(() => aliceKeys.console.some((l) => /Left voice session/.test(l)), { timeout: 30_000 })
    .toBe(true);

  // bob decodes our tone, and we decode bob's.
  await expectWebHears(bob, OURS_HZ);
  await expectWebEncrypted(bob);
  const heard = await expectPeerHears(peer, 2, WEB_HZ);
  const report = await peer.report();
  expectPeerClean(report, heard.now_ms);
  expect(report.ownership).toBe("held_here");
  // bob's page saw alice's key change to the new device's, as it should.
  expect(bobKeys.notices.length, "no new-device notice on bob's page").toBeGreaterThan(0);
  expect(aliceKeys.errors).toEqual([]);
  expect(bobKeys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("the call moves from our client to the web client and still decrypts", async ({
  server,
  alice,
  bob,
}) => {
  const aliceKeys = watchKeyErrors(alice, 1);
  const bobKeys = watchKeyErrors(bob, 1);
  await setPrefs(alice, PLAIN_MIC);
  await setPrefs(bob, PLAIN_MIC);
  // alice's call is on our client, with bob (web).
  const peer = runPeer(server, "alice", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await joinVoice(bob);
  await expectWebHears(bob, OURS_HZ);
  await expectPeerHears(peer, 2, WEB_HZ);

  // alice joins on the web client: the call moves there.
  await joinVoice(alice);
  let movedAt = 0; // the peer's clock when it learned of the move
  await until("our client sees the call elsewhere", async () => {
    const r = await peer.report();
    const moved = typeof r.ownership === "object" && "elsewhere_on_account" in r.ownership;
    if (moved) movedAt = r.now_ms;
    return moved;
  });
  await peer.next("engine_state", (l) => /MovedToOtherDevice/.test(l.text));
  await expectWebHears(alice, WEB_HZ);
  await expectWebHears(bob, WEB_HZ);
  await expectWebEncrypted(alice);
  await expectWebEncrypted(bob);
  // bob no longer hears our tone: that track ended with the move.
  await until("our track is gone for bob", async () =>
    (await webTones(bob, OURS_HZ, 1_000)).every((t) => !clean(t, OURS_HZ)),
  );
  // The moved client stays out (it never rejoins by itself).
  await alice.waitForTimeout(6_000);
  const report = await peer.report();
  expect(report.ownership).toEqual({ elsewhere_on_account: expect.any(Number) });
  // Its engine ended the call cleanly: no error, a secured call, no
  // unencrypted track, trusted peers, no cryptor failure after the move.
  expectPeerClean(report, movedAt);
  expect(aliceKeys.errors).toEqual([]);
  expect(bobKeys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

/** The web client's camera, drawn by our client as a 320x180 tile: pictures
 *  keep coming, in the tile's size, and show something. A frame that does not
 *  decrypt never decodes, so a picture proves the whole path. */
async function expectPeerSees(peer: Peer, what: string) {
  let start: number | undefined;
  await expect
    .poll(
      async () => {
        const seen = (await peer.report()).pictures;
        if (!seen || seen.state !== "Showing" || seen.shades < 10) return false;
        start ??= seen.count as number;
        return seen.count >= start + 20;
      },
      { timeout: 60_000, intervals: [300], message: `the peer never saw ${what}` },
    )
    .toBe(true);
  const seen = (await peer.report()).pictures;
  // Chromium's fake camera is 16:9 or 4:3; both fill the tile's height.
  expect(seen.height).toBe(180);
  expect([240, 320]).toContain(seen.width);
}

/** The formats of the video the page sends or receives now. */
const videoFormats = (page: Page, way: "outbound-rtp" | "inbound-rtp") =>
  page.evaluate(async (way) => {
    const formats = new Set<string>();
    for (const p of (window as any).__ocMedia.peers as RTCPeerConnection[]) {
      if (p.connectionState === "closed") continue;
      const stats = await p.getStats();
      stats.forEach((s) => {
        if (s.type === way && s.kind === "video" && (s.framesSent || s.framesDecoded) && s.codecId)
          formats.add(String(stats.get(s.codecId)?.mimeType).toLowerCase());
      });
    }
    return [...formats];
  }, way);

// The web client sends VP9 only while every other client in the call says it
// can show it, so that case also proves what ours announces.
for (const format of ["vp8", "vp9"])
  test(`our client shows the web client's camera (${format})`, async ({ server, alice }) => {
    const keys = watchKeyErrors(alice);
    await setPrefs(alice, { ...PLAIN_MIC, videoCodec: format });
    await joinVoice(alice);
    const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
    await peer.next("ready");
    peer.send("join");
    await peer.secured();
    await expectWebHears(alice, OURS_HZ);
    await alice.locator(".voice-widget button[aria-label='Camera']").click();

    peer.send("watch 1");
    await expectPeerSees(peer, "the camera");
    expect(await videoFormats(alice, "outbound-rtp")).toEqual([`video/${format}`]);
    // Closed and opened again: received anew.
    peer.send("unwatch");
    await alice.waitForTimeout(1_500);
    peer.send("watch 1");
    await expectPeerSees(peer, "the camera again");
    // The camera goes off: the view waits.
    await alice.locator(".voice-widget button[aria-label='Camera']").click();
    await until("the view waits", async () => (await peer.report()).pictures.state === "Waiting");

    const heard = await expectPeerHears(peer, 1, WEB_HZ);
    expectPeerClean(await peer.report(), heard.now_ms);
    expect(keys.errors).toEqual([]);
    expect((await peer.quit()).code).toBe(0);
  });

/** The colour of the tile that shows the camera of `user`: our peer's camera
 *  is all red, then all blue, each for half a second. */
const tileColour = (page: Page, user: number) =>
  page.evaluate((user) => {
    const video = document.querySelector<HTMLVideoElement>(`.video-cell[data-user-id='${user}'] video`);
    if (!video?.videoWidth) return "none";
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 1;
    const context = canvas.getContext("2d")!;
    context.drawImage(video, 0, 0, 1, 1);
    const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
    if (r > 180 && g < 80 && b < 80) return "red";
    return b > 180 && r < 80 && g < 80 ? "blue" : `${r},${g},${b}`;
  }, user);

for (const format of ["vp8", "vp9"])
  test(`the web client shows our client's camera (${format})`, async ({ server, alice }) => {
    const keys = watchKeyErrors(alice);
    await setPrefs(alice, PLAIN_MIC);
    await joinVoice(alice);
    const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
    await peer.next("ready");
    peer.send(`format ${format}`);
    peer.send("join");
    await peer.secured();
    await expectWebHears(alice, OURS_HZ);

    // Off and on again: a new track each time.
    for (const time of ["first", "second"]) {
      peer.send("camera on");
      await watchCamera(alice, 2);
      for (const colour of ["red", "blue"])
        await expect
          .poll(() => tileColour(alice, 2), {
            timeout: 30_000,
            intervals: [100],
            message: `the web client never saw ${colour} the ${time} time`,
          })
          .toBe(colour);
      expect(await videoFormats(alice, "inbound-rtp")).toContain(`video/${format}`);
      peer.send("camera off");
      await expect(alice.locator(".video-cell[data-user-id='2'] video")).toHaveCount(0, { timeout: 15_000 });
    }

    const heard = await expectPeerHears(peer, 1, WEB_HZ);
    expectPeerClean(await peer.report(), heard.now_ms);
    expect(keys.errors).toEqual([]);
    expect((await peer.quit()).code).toBe(0);
  });

/** The strongest tone on the left and on the right, and its share of that
 *  side's power. */
type Sides = { left: { hz: number; share: number }; right: { hz: number; share: number } };

/** What our peer's app plays (tests/interop/src/sounds.rs), and what the web
 *  client's shared screen does. */
const OUR_SOUND = [990, 1320] as const;
const WEB_SOUND = [770, 1210] as const;

/** Whether the left has the first tone and the right the second, each alone. */
const apart = (sides: Sides | undefined, [left, right]: readonly [number, number]) =>
  sides !== undefined &&
  Math.abs(sides.left.hz - left) <= 10 &&
  Math.abs(sides.right.hz - right) <= 10 &&
  sides.left.share > 0.8 &&
  sides.right.share > 0.8;

/** Left and right of every live inbound audio track of the page. */
const webSides = (page: Page) =>
  page.evaluate(async () => {
    const tracks: MediaStreamTrack[] = (window as any).__ocMedia.peers
      .filter((p: RTCPeerConnection) => p.connectionState !== "closed")
      .flatMap((p: RTCPeerConnection) => p.getReceivers().map((r) => r.track))
      .filter((t: MediaStreamTrack) => t.kind === "audio" && t.readyState === "live");
    const ctx = new AudioContext({ sampleRate: 48_000 });
    await ctx.resume();
    const probes = tracks.map((track) => {
      const splitter = ctx.createChannelSplitter(2);
      ctx.createMediaStreamSource(new MediaStream([track])).connect(splitter);
      return [0, 1].map((side) => {
        const analyser = ctx.createAnalyser();
        analyser.fftSize = 16384;
        analyser.smoothingTimeConstant = 0;
        splitter.connect(analyser, side);
        return analyser;
      });
    });
    await new Promise((r) => setTimeout(r, 1_000));
    const measure = (analyser: AnalyserNode) => {
      const db = new Float32Array(analyser.frequencyBinCount);
      analyser.getFloatFrequencyData(db);
      const bin = ctx.sampleRate / analyser.fftSize;
      const power = [...db].map((v, i) =>
        Number.isFinite(v) && i * bin >= 100 && i * bin <= 4_000 ? 10 ** (v / 10) : 0,
      );
      const total = power.reduce((a, b) => a + b, 0);
      const best = power.indexOf(Math.max(...power));
      const near = power.slice(Math.max(0, best - 5), best + 6).reduce((a, b) => a + b, 0);
      return { hz: total > 0 ? best * bin : 0, share: total > 0 ? near / total : 0 };
    };
    const out = probes.map(([left, right]) => ({ left: measure(left), right: measure(right) }));
    await ctx.close();
    return out;
  });

test("the web client hears our client's music, left and right apart", async ({ server, alice }) => {
  const keys = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await joinVoice(alice);
  const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await expectWebHears(alice, OURS_HZ);
  await openCall(alice);

  // Off and on again: a new track, which the web client goes on listening to
  // when it comes soon.
  const card = alice.locator("[data-music-id='2']");
  for (const time of ["first", "second"]) {
    peer.send("music on");
    if (time === "first")
      await card.locator("[data-music-control='listen']").click({ timeout: 30_000 });
    let last: Sides[] = [];
    await expect
      .poll(async () => (last = await webSides(alice)).some((t) => apart(t, OUR_SOUND)), {
        timeout: 30_000,
        message: `no stereo music the ${time} time`,
      })
      .toBe(true)
      .catch((e) => {
        throw new Error(`${e.message}\nlast heard: ${JSON.stringify(last)}`);
      });
    // The voice goes on beside it.
    await expectWebHears(alice, OURS_HZ);
    peer.send("music off");
    await expect(card).toHaveCount(0, { timeout: 15_000 });
  }

  expect((await webSides(alice)).some((t) => apart(t, OUR_SOUND))).toBe(false);
  await expectWebEncrypted(alice);
  const heard = await expectPeerHears(peer, 1, WEB_HZ);
  expectPeerClean(await peer.report(), heard.now_ms);
  expect(keys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("our client hears the sound of the web client's screen, left and right apart", async ({
  server,
  alice,
}) => {
  const keys = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await joinVoice(alice);
  const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await expectWebHears(alice, OURS_HZ);

  // Chromium's own fake screen has the microphone as its sound: give the
  // page a screen with a tone on each side instead.
  await alice.evaluate(async ([left, right]) => {
    const ctx = new AudioContext({ sampleRate: 48_000 });
    await ctx.resume();
    const merger = ctx.createChannelMerger(2);
    [left, right].forEach((hz, side) => {
      const tone = ctx.createOscillator();
      tone.frequency.value = hz;
      const gain = ctx.createGain();
      gain.gain.value = 0.25;
      tone.connect(gain).connect(merger, 0, side);
      tone.start();
    });
    const canvas = document.createElement("canvas");
    canvas.width = 640;
    canvas.height = 360;
    const context = canvas.getContext("2d")!;
    setInterval(() => {
      context.fillStyle = `hsl(${(performance.now() / 10) % 360} 80% 50%)`;
      context.fillRect(0, 0, 640, 360);
    }, 50);
    navigator.mediaDevices.getDisplayMedia = async () => {
      const sound = ctx.createMediaStreamDestination();
      sound.channelCount = 2;
      merger.connect(sound);
      return new MediaStream([
        ...canvas.captureStream(20).getVideoTracks(),
        ...sound.stream.getAudioTracks(),
      ]);
    };
  }, WEB_SOUND);
  await startShare(alice);

  const theirs = async () =>
    ((await peer.report()).heard_shared as any[]).find((h) => h.user === 1 && h.sound === "Stream");
  // Nobody watches: nothing is received.
  await alice.waitForTimeout(3_000);
  expect(await theirs()).toBeUndefined();
  // Watched, not any more, and again.
  for (const time of ["first", "second"]) {
    peer.send("hear-screen 1");
    await until(`the screen's sound is heard the ${time} time`, async () => {
      const heard = await theirs();
      return heard?.idle_ms < 500 && apart(heard, WEB_SOUND);
    });
    peer.send("unhear-screen");
    // The track is paused, not left (G-643): silence.
    await until("its sound stops", async () => {
      const { left, right } = await theirs();
      return left.hz === 0 && right.hz === 0;
    });
  }

  const heard = await expectPeerHears(peer, 1, WEB_HZ);
  expectPeerClean(await peer.report(), heard.now_ms);
  expect(keys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

/** What our peer's screen shows in turn (tests/interop/src/screens.rs). */
const SCREEN_COLOURS = { green: [40, 170, 60], orange: [230, 140, 30] };

/** The middle of the shared screen as the page shows it, and its size. */
const shownScreen = (page: Page) =>
  page.evaluate(() => {
    const video = document.querySelector<HTMLVideoElement>(
      ".video-cell[data-stream-type='screenshare'] video",
    );
    if (!video?.videoWidth) return null;
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 1;
    const context = canvas.getContext("2d")!;
    context.drawImage(video, 0, 0, 1, 1);
    return {
      colour: [...context.getImageData(0, 0, 1, 1).data].slice(0, 3),
      height: video.videoHeight,
    };
  });

// Made by libwebrtc, or by a graphics card (docs/architecture/screen-share.md): the second
// changes to the first for a smaller copy, and back.
for (const makesVideo of [false, true])
test(`the web client shows our client's screen, with its sound${makesVideo ? ", made by a graphics card" : ""}`, async ({ server, alice }) => {
  const keys = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await joinVoice(alice);
  const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ, makesVideo });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await expectWebHears(alice, OURS_HZ);
  await openCall(alice);

  const tile = alice.locator(".video-cell[data-stream-type='screenshare']");
  const expectScreen = async (what: string, ...heights: number[]) => {
    let last: unknown;
    for (const [name, want] of Object.entries(SCREEN_COLOURS))
      await expect
        .poll(
          async () => {
            const shown = await shownScreen(alice);
            last = shown;
            // The right video colours: others shift the green by 20 and more.
            return (
              shown !== null &&
              heights.includes(shown.height) &&
              want.every((v, i) => Math.abs(v - shown.colour[i]!) <= 10)
            );
          },
          { timeout: 45_000, intervals: [100] },
        )
        .toBe(true)
        .catch((e) => {
          throw new Error(`no ${name} ${what}: ${JSON.stringify(last)}\n${e.message}`);
        });
  };

  const expectOwn = async (gives: string, ...heights: number[]) => {
    const own = { gives, codec: gives === "Video" ? "H.264" : "VP8" };
    let last: any;
    await until(`${gives} of ${heights.join(" or ")} lines go out as ${own.codec}`, async () => {
      last = (await peer.report()).own_screen;
      return last.gives === own.gives && last.codec === own.codec && heights.includes(last.height);
    }).catch((e) => {
      throw new Error(`${e.message}\nlast: ${JSON.stringify(last)}`);
    });
  };
  const gives = makesVideo ? "Video" : "Pictures";

  peer.send("share sharp");
  await tile.locator("[data-tile-control='watch']").click({ timeout: 30_000 });
  await expectScreen("on the sharp screen", 900);
  await expectOwn(gives, 900);
  let last: Sides[] = [];
  await expect
    .poll(async () => (last = await webSides(alice)).some((t) => apart(t, OUR_SOUND)), {
      timeout: 30_000,
    })
    .toBe(true)
    .catch((e) => {
      throw new Error(`${e.message}\nlast heard: ${JSON.stringify(last)}`);
    });

  // Shared in another way: on the same track, and then on a new one, both in
  // the tile that is being watched.
  peer.send("share smooth");
  await expectScreen("on the smooth screen", 720);
  await expectOwn(gives, 720);
  peer.send("share copied");
  await expectScreen("on the screen with a smaller copy", 720, 900);
  await expectOwn("Pictures", 720, 900);
  if (makesVideo) {
    peer.send("share sharp");
    await expectScreen("without the copy again", 900);
    await expectOwn(gives, 900);
  }
  await expect(tile).toHaveCount(1);
  peer.send("share off");
  await expect(tile).toHaveCount(0, { timeout: 15_000 });
  await until("its sound is over", async () =>
    (await webSides(alice)).every((t) => !apart(t, OUR_SOUND)),
  );

  await expectWebEncrypted(alice);
  const heard = await expectPeerHears(peer, 1, WEB_HZ);
  expectPeerClean(await peer.report(), heard.now_ms);
  expect(keys.errors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

/** SHA-256 of the server's leaf certificate, colon hex (the peer's --pin). */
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

test("two of our clients over a self-signed server: pinned REST, WebSocket and signalling", async () => {
  const server: TestServer = await startTestServer({ tls: true, livekit: true });
  const peers: Peer[] = [];
  try {
    const pin = await leafPin(server.port);
    const a = runPeer(server, "alice", { tone: OURS_HZ, expect: 550, pin });
    const b = runPeer(server, "bob", { tone: 550, expect: OURS_HZ, pin });
    peers.push(a, b);
    await Promise.all([a.next("ready"), b.next("ready")]);
    a.send("join");
    await a.secured();
    b.send("join");
    await b.secured();
    const [ra, rb] = await Promise.all([expectPeerHears(a, 2, 550), expectPeerHears(b, 1, OURS_HZ)]);
    expectPeerClean(await a.report(), ra.now_ms);
    expectPeerClean(await b.report(), rb.now_ms);
    for (const p of peers) expect((await p.quit()).code).toBe(0);
  } finally {
    for (const p of peers) void p.quit();
    await server.close();
  }
});
