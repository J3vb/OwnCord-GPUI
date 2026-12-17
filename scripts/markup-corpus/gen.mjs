// Writes the markup parity corpus: every input in cases.json plus seeded
// random inputs, each with the blocks and runs the current client's parser
// and renderer produce, in the normalised form owncord-text's corpus test
// compares against. Run by scripts/markup-corpus.sh at the pinned commit.
import { readFileSync, writeFileSync } from "node:fs";

const src = process.env.OWNCORD_CLIENT_SRC;
const commit = process.env.OWNCORD_COMMIT;
const [casesPath, outPath] = process.argv.slice(2);

const { parsedFor } = await import(`${src}/features/messaging/content/contentParse.ts`);
const { URL_REGEX, stripUrlTrailingPunctuation, MESSAGE_LINK_REGEX, INVITE_LINK_REGEX } =
  await import(`${src}/features/messaging/content/contentRegex.ts`);
const { parseMessageLink, parseInviteLink } = await import(`${src}/lib/nav/deepLink.ts`);

// These modules import the stores, so their patterns are read from the source.
function exportedRegex(file, name) {
  const text = readFileSync(`${src}/${file}`, "utf8");
  const m = new RegExp(`export const ${name} = (/.*/[a-z]*);`).exec(text);
  if (m === null) throw new Error(`${name} not found in ${file}`);
  return (0, eval)(m[1]);
}
const MENTION_TOKEN_REGEX = exportedRegex("features/messaging/mentions.ts", "MENTION_TOKEN_REGEX");
const CHANNEL_TOKEN_REGEX = exportedRegex("features/messaging/mentions.ts", "CHANNEL_TOKEN_REGEX");
const ID_MENTION_REGEX = exportedRegex("features/messaging/mentions.ts", "ID_MENTION_REGEX");
const ROLE_MENTION_REGEX = exportedRegex("features/messaging/mentions.ts", "ROLE_MENTION_REGEX");
const EMOJI_TOKEN_REGEX = exportedRegex("features/messaging/content/customEmoji.ts", "EMOJI_TOKEN_REGEX");
for (const [file, needle] of [
  ["features/messaging/content/attachmentUrls.ts", 'parsed.protocol === "http:" || parsed.protocol === "https:"'],
  ["features/messaging/content/contentInline.ts", "!/^https?:\\/\\//i.test(node.url) || !isSafeUrl(node.url)"],
]) {
  if (!readFileSync(`${src}/${file}`, "utf8").includes(needle)) {
    throw new Error(`${file} changed: review the link rules this script mirrors`);
  }
}

/** attachmentUrls.ts isSafeUrl, with the app origin as the base. */
function isSafeUrl(url) {
  try {
    const parsed = new URL(url, "http://tauri.localhost");
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

function convert(input) {
  const out = { input, blocks: [], links: [] };
  let spoilers = 0;
  let block = null;

  const run = (ctx, t, k = "text") => {
    if (t === "" && k === "text") return;
    block.runs.push({ t, s: [...ctx.styles].sort(), k, link: ctx.link, spoiler: ctx.spoiler });
  };
  const newLink = (target, form) => out.links.push({ target, form }) - 1;
  // A link or spoiler that draws nothing (an empty code span) is an empty,
  // invisible element in the client; the normalised form leaves it out.
  const runCount = () => out.blocks.reduce((n, b) => n + b.runs.length, 0);
  const mark = () => ({ runs: runCount(), links: out.links.length, spoilers });
  const dropIfEmpty = (m) => {
    if (runCount() === m.runs) {
      out.links.length = m.links;
      spoilers = m.spoilers;
    }
  };

  // contentMentions.ts renderMentionSegment, with every reference resolving.
  function mentionSegment(text, ctx) {
    const matches = [];
    const collect = (regex, build) => {
      for (const m of text.matchAll(regex)) {
        const k = build(m);
        if (k !== null) matches.push({ start: m.index, end: m.index + m[0].length, k });
      }
    };
    collect(MESSAGE_LINK_REGEX, (m) => {
      const link = parseMessageLink(m[0]);
      return link === null ? null : { message_link: [link.channelId, link.messageId] };
    });
    // A chip inside a masked link is put back as the text it was typed as.
    collect(INVITE_LINK_REGEX, (m) => (parseInviteLink(m[0]) === null ? null : ctx.masked ? "text" : "invite_link"));
    collect(ID_MENTION_REGEX, (m) => ({ user: Number(m[1]) }));
    collect(ROLE_MENTION_REGEX, (m) => ({ role: Number(m[1]) }));
    for (const m of text.matchAll(MENTION_TOKEN_REGEX)) {
      if (m[3] === "@") continue;
      const start = m.index + m[1].length;
      const lower = m[2].toLowerCase();
      const k = lower === "everyone" ? "everyone" : lower === "here" ? "here" : { name: m[2] };
      matches.push({ start, end: start + m[2].length + 1, k });
    }
    for (const m of text.matchAll(CHANNEL_TOKEN_REGEX)) {
      const start = m.index + m[1].length;
      matches.push({ start, end: start + m[2].length + 1, k: { channel: m[2] } });
    }
    collect(EMOJI_TOKEN_REGEX, (m) => ({ emoji: m[1] }));
    // Parser rule (docs/parity.md): an emoji token running into a pasted
    // link gives way, as in the client when no emoji has that shortcode.
    const links = matches.filter((m) => m.k === "invite_link" || m.k === "text" || m.k?.message_link);
    for (let i = matches.length - 1; i >= 0; i--) {
      const m = matches[i];
      if (m.k?.emoji !== undefined && links.some((l) => m.start < l.end && l.start < m.end)) matches.splice(i, 1);
    }
    matches.sort((a, b) => a.start - b.start);
    let last = 0;
    for (const m of matches) {
      if (m.start < last) continue;
      run(ctx, text.slice(last, m.start));
      run(ctx, text.slice(m.start, m.end), m.k);
      last = m.end;
    }
    run(ctx, text.slice(last));
  }

  // contentInline.ts renderMentions.
  function textNode(text, ctx) {
    let last = 0;
    for (const m of text.matchAll(URL_REGEX)) {
      if (m.index > last) mentionSegment(text.slice(last, m.index), ctx);
      const raw = m[0];
      const url = stripUrlTrailingPunctuation(raw);
      if (isSafeUrl(url)) {
        run({ ...ctx, link: newLink(url, "bare") }, url);
        run(ctx, raw.slice(url.length));
      } else {
        run(ctx, raw);
      }
      last = m.index + raw.length;
    }
    if (last < text.length) mentionSegment(text.slice(last), ctx);
  }

  // contentInline.ts appendInline.
  function inline(nodes, ctx) {
    for (const node of nodes) {
      switch (node.type) {
        case "text":
          textNode(node.value, ctx);
          break;
        case "code":
          run({ ...ctx, styles: new Set([...ctx.styles, "code"]) }, node.value);
          break;
        case "link":
          if (/^https?:\/\//i.test(node.url) && isSafeUrl(node.url)) {
            const m = mark();
            inline(node.children, { ...ctx, link: newLink(node.url, "masked"), masked: true });
            dropIfEmpty(m);
          } else {
            run(ctx, node.raw);
          }
          break;
        case "url":
          if (isSafeUrl(node.url)) run({ ...ctx, link: newLink(node.url, "angle") }, node.url);
          else run(ctx, node.raw);
          break;
        case "timestamp":
          run(ctx, "", { timestamp: [node.unix, node.style] });
          break;
        case "spoiler": {
          // The port uncovers a nested spoiler with its outer one.
          if (ctx.spoiler !== null) {
            inline(node.children, ctx);
            break;
          }
          const m = mark();
          inline(node.children, { ...ctx, spoiler: spoilers++ });
          dropIfEmpty(m);
          break;
        }
        default:
          inline(node.children, { ...ctx, styles: new Set([...ctx.styles, node.type]) });
      }
    }
  }

  const ROOT = { styles: new Set(), link: null, spoiler: null, masked: false };
  const startBlock = (b) => {
    block = { ...b, runs: [] };
    out.blocks.push(block);
  };

  // contentBlocks.ts renderParsedBlocks and renderParsedList.
  function blocks(list, quote) {
    for (const b of list) {
      if (b.type === "quote") {
        blocks(b.blocks, quote + 1);
      } else if (b.type === "list") {
        let rootCount = 0;
        let sub = null;
        for (const item of b.items) {
          if (item.level === 1 && rootCount > 0) {
            sub ??= { ordered: item.ordered, count: 0 };
            sub.count++;
            startBlock({ kind: "li", quote, level: 1, ordered: sub.ordered, number: sub.ordered ? sub.count : 0 });
          } else {
            sub = null;
            const number = b.ordered ? b.start + rootCount : 0;
            rootCount++;
            startBlock({ kind: "li", quote, level: 0, ordered: b.ordered, number });
          }
          inline(item.inline, ROOT);
        }
      } else {
        const kind = b.type === "heading" ? `h${b.level}` : b.type === "subtext" ? "sub" : "p";
        startBlock({ kind, quote });
        inline(b.inline, ROOT);
      }
    }
  }

  for (const segment of parsedFor(input, undefined).segments) {
    if (segment.kind === "code") {
      startBlock({ kind: "code", quote: 0, lang: segment.lang });
      run({ ...ROOT, styles: new Set(["code"]) }, segment.code);
    } else {
      blocks(segment.blocks, 0);
    }
  }
  return out;
}

// Seeded random inputs over the grammar's tokens (mulberry32).
function randomInputs(count, seed, maxTokens) {
  let a = seed >>> 0;
  const rand = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const TOKENS = [
    "**", "*", "_", "__", "___", "***", "~~", "||", "|", "`", "``", "```", "\\", "\\*", "[", "]", "(", ")",
    "<", ">", "<t:1700000000:R>", "<t:-5>", "<t:", "https://a.example/x_y", "http://b.example/(c)",
    "<https://c.example>", "HTTPS://Up.example", "https://", "@bob", "@everyone", "@Here", "@a.b-",
    "<@5>", "<@&3>", "<@0>", "#general", "#", ":wave:", ":", "owncord://message/1/2",
    "owncord://invite/abc", "owncord://message/0/2", "\n", "\n\n", "> ", ">>> ", "# ", "## ", "### ",
    "-# ", "- ", "* ", "  - ", "1. ", "12) ", " ", "a", "bc", "word", "é", "日本", "😀", "\r", "\u2028",
    ".", ",", "!", "-", "\t", "\u00a0", "lang\n", "x@y",
  ];
  const inputs = [];
  for (let i = 0; i < count; i++) {
    const len = 1 + Math.floor(rand() * maxTokens);
    let s = "";
    for (let j = 0; j < len; j++) s += TOKENS[Math.floor(rand() * TOKENS.length)];
    inputs.push(s);
  }
  return inputs;
}

const handWritten = JSON.parse(readFileSync(casesPath, "utf8"));
// MARKUP_CORPUS_RANDOM=count:seed[:tokens] makes a larger one-off corpus for local runs.
const [count, seed, tokens = 16] = (process.env.MARKUP_CORPUS_RANDOM ?? "800:52445").split(":").map(Number);
const inputs = [...handWritten, ...randomInputs(count, seed, tokens)];
const lines = [JSON.stringify({ owncord_commit: commit, hand_written: handWritten.length })];
for (const input of inputs) lines.push(JSON.stringify(convert(input)));
writeFileSync(outPath, `${lines.join("\n")}\n`);
console.log(`${inputs.length} cases written to ${outPath}`);
