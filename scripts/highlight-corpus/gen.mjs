// Writes the code colouring parity corpus: every case in cases.json plus
// seeded random inputs, each with the tokens the current client produces.
// Run by scripts/highlight-corpus.sh at the pinned commit.
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [sourcePath, casesPath, outPath] = process.argv.slice(2);
const { highlightCode, resolveLanguage } = await import(pathToFileURL(sourcePath).href);

const { cases, pieces } = JSON.parse(readFileSync(casesPath, "utf8"));
const [count, seed] = (process.env.HIGHLIGHT_CORPUS_RANDOM ?? "60:1").split(":").map(Number);

let state = seed >>> 0 || 1;
function next(limit) {
  state ^= state << 13;
  state ^= state >>> 17;
  state ^= state << 5;
  state >>>= 0;
  return state % limit;
}

const random = Object.keys(pieces).filter((tag) => tag !== "any");
for (let i = 0; i < count; i++) {
  for (const tag of random) {
    const soup = [...pieces.any, ...pieces[tag]];
    let code = "";
    for (let n = next(24) + 1; n > 0; n--) code += soup[next(soup.length)];
    cases.push([tag, code]);
  }
}

const lines = cases.map(([tag, code]) =>
  JSON.stringify([
    tag,
    code,
    highlightCode(code, resolveLanguage(tag)).map((t) =>
      t.ansi === undefined ? [t.text, t.cls] : [t.text, t.cls, t.ansi],
    ),
  ]),
);
writeFileSync(outPath, lines.join("\n") + "\n");
console.log(`${lines.length} cases written to ${outPath}`);
