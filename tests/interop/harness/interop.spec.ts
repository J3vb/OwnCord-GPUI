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
// J3vb/OwnCord code (AGPL-3.0) and are imported, not copied. The first
// harness of this kind is probes/voice-interop/harness/gpui-probe.spec.ts.
//
// Requires OWNCORD_E2E_LIVEKIT_BINARY and OWNCORD_INTEROP_PEER (the program).
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { connect } from "node:tls";
import type { Page } from "@playwright/test";
import { test, expect } from "../fullstack/fixtures";
import { startTestServer, TEST_PASSWORD, type TestServer } from "../support/server";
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

test.use({ media: true });
test.setTimeout(240_000);

const peerBinary = process.env.OWNCORD_INTEROP_PEER;
test.skip(!peerBinary || !process.env.OWNCORD_E2E_LIVEKIT_BINARY, "needs the peer and LiveKit");

type Line = { event: string } & Record<string, any>;

/** The `interop_peer` program: lines out, commands in. */
function runPeer(
  server: { origin: string },
  user: string,
  opts: { tone: number; expect: number; pin?: string },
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
    ],
    { env: { ...process.env, OWNCORD_INTEROP_PASSWORD: TEST_PASSWORD, RUST_LOG: "warn" } },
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
  const send = (cmd: string) => child.stdin.write(`${cmd}\n`);
  /** A fresh report of what the peer heard and what its engine said. */
  const report = async (): Promise<Line> => {
    const before = lines.filter((l) => l.event === "report").length;
    send("report");
    return next("report", (l) => lines.filter((x) => x.event === "report").indexOf(l) >= before);
  };
  const quit = async () => {
    if (!exited) send("quit");
    return done;
  };
  /** The engine reached a secured connection (the key is in use). */
  const secured = (after = 0) =>
    next("engine_state", (l) => /Connected \{ secured: true \}/.test(l.text) && lines.indexOf(l) >= after);
  return { lines, send, next, report, quit, secured, done };
}
type Peer = ReturnType<typeof runPeer>;

/** The web client's notice that a user's key is new: expected when the same
 *  account moves a call between devices, since each device has its own key. */
const NEW_DEVICE = /new device key — accepted and pinned|peer public key changed/;

/** The web client's E2EE complaints (decrypt failures, key errors). With
 *  `moved`, the new-device notice of a call move is not a complaint. */
function watchKeyErrors(page: Page, moved = false): string[] {
  const errors: string[] = [];
  page.on("console", (msg) => {
    const text = msg.text();
    if (
      (msg.type() === "error" || msg.type() === "warning") &&
      /E2EE|decrypt|encryption|InvalidKey|MissingKey/i.test(text) &&
      !(moved && NEW_DEVICE.test(text))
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

type WebTone = { hz: number; rms: number };

/** The dominant frequency and level of every live inbound audio track of the
 *  page (what the web client's own peer connections decoded), through a
 *  Web Audio analyser. */
async function webTones(page: Page, ms = 1500): Promise<WebTone[]> {
  return page.evaluate(async (ms) => {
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
      for (let i = Math.ceil(100 / binHz); i < Math.floor(4000 / binHz); i++)
        if (p.power[i] > p.power[best]) best = i;
      return { hz: p.rounds > 0 && p.power[best] > 0 ? best * binHz : 0, rms };
    });
    await ctx.close();
    return out;
  }, ms);
}

const near = (hz: number, want: number) => Math.abs(hz - want) <= 15;

/** Waits until some live inbound track of `page` carries `want` Hz. */
async function expectWebHears(page: Page, want: number, timeout = 45_000) {
  let last: WebTone[] = [];
  await expect
    .poll(
      async () => {
        last = await webTones(page);
        return last.some((t) => near(t.hz, want) && t.rms > 100);
      },
      { timeout, message: `the web client never decoded a ${want} Hz tone; saw ${JSON.stringify(last)}` },
    )
    .toBe(true);
}

/** What the peer heard from `user` in its last second. */
function heardFrom(report: Line, user: number) {
  return (report.heard as any[]).find((h) => h.user === user);
}

/** The peer decodes `from`'s tone: loud enough, at the right frequency, and
 *  most of the power sits there. */
function expectPeerHears(report: Line, from: number, hz: number) {
  const h = heardFrom(report, from);
  expect(h, `the peer heard nothing from user ${from}: ${JSON.stringify(report.heard)}`).toBeTruthy();
  expect(h.idle_ms, `audio from user ${from} stopped`).toBeLessThan(1500);
  expect(h.rms).toBeGreaterThan(500);
  expect(Math.abs(h.dominant_hz - hz)).toBeLessThanOrEqual(10);
  expect(h.expected_share).toBeGreaterThan(0.5);
}

/** No key errors, no E2EE failures, no engine errors on the peer's side. */
function expectPeerClean(report: Line) {
  expect(report.errors, "engine errors").toEqual([]);
  expect(report.secured_connects).toBeGreaterThan(0);
  for (const p of report.peers as string[])
    expect(p, "a peer was not trusted").not.toMatch(/Unverified|Blocked|StoreFailed/);
}

async function until(what: string, f: () => Promise<boolean> | boolean, timeout = 30_000) {
  await expect.poll(f, { timeout, message: what }).toBe(true);
}

test("the web client holds the key; our client joins; both hear each other's tone", async ({
  server,
  alice,
}) => {
  const keyErrors = watchKeyErrors(alice);
  await setPrefs(alice, PLAIN_MIC);
  await joinVoice(alice); // alice, user 1: the lowest id, so the key holder
  const peer = runPeer(server, "bob", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();

  await expectWebHears(alice, OURS_HZ);
  const energy = await energyOver(alice, 4_000);
  expect(energy.energy).toBeGreaterThan(0.01);
  await until("our client decodes the web tone", async () => {
    const h = heardFrom(await peer.report(), 1);
    return !!h && h.expected_share > 0.5;
  });
  const report = await peer.report();
  expectPeerHears(report, 1, WEB_HZ);
  expectPeerClean(report);
  expect(report.frames_sent).toBeGreaterThan(100);
  expect(keyErrors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("our client holds the key; the web client joins; both hear each other's tone", async ({
  server,
  bob,
}) => {
  const keyErrors = watchKeyErrors(bob);
  await setPrefs(bob, PLAIN_MIC);
  // alice (user 1) is the lowest id, so our client is the key holder and
  // offers the key to the web client when it joins.
  const peer = runPeer(server, "alice", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await joinVoice(bob);

  await expectWebHears(bob, OURS_HZ);
  await until("our client decodes the web tone", async () => {
    const h = heardFrom(await peer.report(), 2);
    return !!h && h.expected_share > 0.5;
  });
  const report = await peer.report();
  expectPeerHears(report, 2, WEB_HZ);
  expectPeerClean(report);
  expect(keyErrors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("the call moves from the web client to ours and still decrypts", async ({
  server,
  alice,
  bob,
}) => {
  const aliceErrors = watchKeyErrors(alice, true);
  const bobErrors = watchKeyErrors(bob, true);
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
  await expect(alice.locator(".voice-widget.visible")).toBeHidden({ timeout: 30_000 });

  // bob decodes our tone, and we decode bob's.
  await expectWebHears(bob, OURS_HZ);
  await until("our client decodes bob after the move", async () => {
    const h = heardFrom(await peer.report(), 2);
    return !!h && h.expected_share > 0.5 && h.idle_ms < 1500;
  });
  const report = await peer.report();
  expectPeerHears(report, 2, WEB_HZ);
  expectPeerClean(report);
  expect(report.ownership).toBe("held_here");
  expect(aliceErrors).toEqual([]);
  expect(bobErrors).toEqual([]);
  expect((await peer.quit()).code).toBe(0);
});

test("the call moves from our client to the web client and still decrypts", async ({
  server,
  alice,
  bob,
}) => {
  const aliceErrors = watchKeyErrors(alice, true);
  const bobErrors = watchKeyErrors(bob, true);
  await setPrefs(alice, PLAIN_MIC);
  await setPrefs(bob, PLAIN_MIC);
  // alice's call is on our client, with bob (web).
  const peer = runPeer(server, "alice", { tone: OURS_HZ, expect: WEB_HZ });
  await peer.next("ready");
  peer.send("join");
  await peer.secured();
  await joinVoice(bob);
  await expectWebHears(bob, OURS_HZ);
  await until("our client decodes bob", async () => {
    const h = heardFrom(await peer.report(), 2);
    return !!h && h.expected_share > 0.5;
  });

  // alice joins on the web client: the call moves there.
  await joinVoice(alice);
  await until("our client sees the call elsewhere", async () => {
    const o = (await peer.report()).ownership;
    return typeof o === "object" && "elsewhere_on_account" in o;
  });
  await peer.next("engine_state", (l) => /MovedToOtherDevice/.test(l.text));
  await expectWebHears(alice, WEB_HZ);
  await expectWebHears(bob, WEB_HZ);
  // bob no longer hears our tone: that track ended with the move.
  await until("our track is gone for bob", async () =>
    (await webTones(bob, 500)).every((t) => !near(t.hz, OURS_HZ)),
  );
  // The moved client stays out (it never rejoins by itself).
  await alice.waitForTimeout(6_000);
  const report = await peer.report();
  expect(report.ownership).toEqual({ elsewhere_on_account: expect.any(Number) });
  expect(report.errors, "engine errors").toEqual([]);
  expect(aliceErrors).toEqual([]);
  expect(bobErrors).toEqual([]);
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
    await until("both decode the other's tone", async () => {
      const [ra, rb] = await Promise.all([a.report(), b.report()]);
      const ha = heardFrom(ra, 2);
      const hb = heardFrom(rb, 1);
      return !!ha && !!hb && ha.expected_share > 0.5 && hb.expected_share > 0.5;
    }, 45_000);
    const [ra, rb] = await Promise.all([a.report(), b.report()]);
    expectPeerHears(ra, 2, 550);
    expectPeerHears(rb, 1, OURS_HZ);
    expectPeerClean(ra);
    expectPeerClean(rb);
    for (const p of peers) expect((await p.quit()).code).toBe(0);
  } finally {
    for (const p of peers) void p.quit();
    await server.close();
  }
});
