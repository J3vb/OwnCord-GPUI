// Playwright config for the voice interop harness. Copied by harness/run.sh
// to Client/tests/e2e/config/ in an OwnCord checkout; it extends that
// checkout's fullstack config (J3vb/OwnCord, AGPL-3.0) with a steady 660 Hz
// fake microphone, so the other side can measure a constant tone.
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defineConfig } from "@playwright/test";
import base from "./playwright.config.fullstack";
import { fromClientRoot } from "./clientRoot";
import { fakeMicArgs } from "../support/media";

/** 10 s of a 660 Hz mono sine at amplitude 8000, 48 kHz, 16-bit PCM WAV.
 *  660 Hz fits a whole number of cycles in a second, so the loop is seamless. */
function sineWav(path: string): string {
  const rate = 48_000;
  const n = rate * 10;
  const buf = Buffer.alloc(44 + n * 2);
  buf.write("RIFF", 0);
  buf.writeUInt32LE(36 + n * 2, 4);
  buf.write("WAVEfmt ", 8);
  buf.writeUInt32LE(16, 16);
  buf.writeUInt16LE(1, 20);
  buf.writeUInt16LE(1, 22);
  buf.writeUInt32LE(rate, 24);
  buf.writeUInt32LE(rate * 2, 28);
  buf.writeUInt16LE(2, 32);
  buf.writeUInt16LE(16, 34);
  buf.write("data", 36);
  buf.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++)
    buf.writeInt16LE(Math.round(8000 * Math.sin((2 * Math.PI * 660 * i) / rate)), 44 + i * 2);
  writeFileSync(path, buf);
  return path;
}

// A directory of its own per run: two runs on one machine never share a file.
const wav = sineWav(join(mkdtempSync(join(tmpdir(), "owncord-interop-")), "660hz.wav"));

export default defineConfig({
  ...base,
  outputDir: fromClientRoot("test-results/interop"),
  testDir: fromClientRoot("tests/e2e/interop"),
  globalTimeout: 25 * 60 * 1000,
  retries: 0,
  reporter: [["list"]],
  use: {
    ...base.use,
    launchOptions: {
      ...base.use?.launchOptions,
      // A browser other than Playwright's own build (offline machines).
      executablePath: process.env.OWNCORD_INTEROP_CHROMIUM || undefined,
      args: fakeMicArgs(wav),
    },
  },
});
