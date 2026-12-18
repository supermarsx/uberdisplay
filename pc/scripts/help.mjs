#!/usr/bin/env node
// Builds the in-app documentation from docs/content/*.md.
//
//   node scripts/help.mjs            (or: npm run help, from pc/)   writes both bundles
//   node scripts/help.mjs --check    exits 1 when the checked-in bundles are out of date
//
// One source, two outputs with the same content:
//   pc/app/help/help-data.json                    imported by the host's Help view
//   android/app/src/main/assets/help/help.json    read by the Android Help screen
//
// Each bundle holds the topics as a block model (headings, paragraphs, lists, tables, notes,
// code; text as spans with bold, italic, code and link flags) and a prebuilt search index.
// No HTML is produced and none is accepted: raw HTML in a source file is plain text.
//
// Source format: Markdown with front matter.
//   ---
//   id: pen                       unique, also the file name
//   title: Pen and S Pen
//   section: Using the device     the group in the topic list
//   order: 50                     position inside the section
//   keywords: pen, stylus, ...    extra search words
//   platforms: android|host|both
//   links: host:/input = Open Input; android:settings/pen = Open Pen settings   (optional)
//   ---
// Body: "## " and "### " headings, paragraphs, "- " and "1. " lists, tables, fenced code,
// "> Note: ..." and "> Warning: ..." callouts, **bold**, *italic*, `code`, [text](target).
// Link targets: topic:<id>[#<heading>], host:<view path>, android:settings/<tab>,
// android:screen/<name>, https://...
// Files whose name starts with "_" are not topics.
//
// Uses only Node built-ins, and the TypeScript compiler already in devDependencies to load
// app/help/search.ts (the index is built by the same code that searches it).

import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const pcDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = resolve(pcDir, "..");
export const CONTENT_DIR = join(repoDir, "docs", "content");
export const HOST_OUT = join(pcDir, "app", "help", "help-data.json");
export const ANDROID_OUT = join(repoDir, "android", "app", "src", "main", "assets", "help", "help.json");
const ANDROID_RES = join(repoDir, "android", "app", "src", "main", "res");

/** The order of the sections in the topic list. A section not listed here is an error. */
export const SECTIONS = [
  "Getting started",
  "Connecting",
  "Using the device",
  "Host",
  "Settings reference",
  "System",
  "Troubleshooting",
  "Reference",
];

/** Views of the host a link may open. */
export const HOST_VIEWS = ["/", "/session", "/display", "/driver", "/input", "/settings", "/diagnostics", "/about", "/help"];
/** Settings tabs and screens of the Android app a link may open (see help/HelpLinks.kt). */
export const ANDROID_TARGETS = [
  "settings/connection",
  "settings/display",
  "settings/input",
  "settings/pen",
  "settings/advanced",
  "settings/about",
  "screen/guide",
  "screen/pair",
  "screen/pcs",
  "screen/pentest",
  "screen/sonarpen",
  "screen/diagnostics",
  "screen/permissions",
];

/** Loads app/help/search.ts: transpiled with the installed TypeScript, else by Node itself. */
export async function loadSearch() {
  const file = join(pcDir, "app", "help", "search.ts");
  let ts = null;
  try {
    ts = (await import("typescript")).default;
  } catch {
    ts = null;
  }
  if (!ts) return import(pathToFileURL(file).href);
  const js = ts.transpileModule(readFileSync(file, "utf8"), {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2020 },
  }).outputText;
  return import("data:text/javascript;base64," + Buffer.from(js, "utf8").toString("base64"));
}

export class HelpError extends Error {}

/** Splits a source file into its front matter fields and its body. */
export function parseFrontMatter(source, file = "") {
  const text = source.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  const match = /^---\n([\s\S]*?)\n---\n?([\s\S]*)$/.exec(text);
  if (!match) throw new HelpError(`${file}: no front matter (the file must start with ---)`);
  const fields = {};
  for (const line of match[1].split("\n")) {
    if (!line.trim()) continue;
    const colon = line.indexOf(":");
    if (colon < 1) throw new HelpError(`${file}: front matter line without a colon: ${line}`);
    const key = line.slice(0, colon).trim();
    if (key in fields) throw new HelpError(`${file}: front matter field given twice: ${key}`);
    fields[key] = line.slice(colon + 1).trim();
  }
  for (const key of ["id", "title", "section", "order", "platforms"]) {
    if (!fields[key]) throw new HelpError(`${file}: front matter field missing: ${key}`);
  }
  if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(fields.id)) {
    throw new HelpError(`${file}: id must be lower-case words joined by hyphens: ${fields.id}`);
  }
  if (!/^\d+$/.test(fields.order)) throw new HelpError(`${file}: order must be a whole number`);
  if (!["android", "host", "both"].includes(fields.platforms)) {
    throw new HelpError(`${file}: platforms must be android, host or both`);
  }
  const links = [];
  for (const item of (fields.links ?? "").split(";")) {
    if (!item.trim()) continue;
    const equals = item.indexOf("=");
    if (equals < 1) throw new HelpError(`${file}: links entries are "target = label": ${item.trim()}`);
    links.push({ to: item.slice(0, equals).trim(), label: item.slice(equals + 1).trim() });
  }
  return {
    meta: {
      id: fields.id,
      title: fields.title,
      section: fields.section,
      order: Number(fields.order),
      keywords: (fields.keywords ?? "").split(",").map((word) => word.trim()).filter(Boolean),
      platforms: fields.platforms,
      links,
    },
    body: match[2],
  };
}

/** Heading text to anchor: lower case, words joined by hyphens. */
export function slug(text) {
  return text
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}

/**
 * Inline Markdown to spans: { t: text, b?: 1, i?: 1, c?: 1, to?: target }.
 * Anything that is not complete markup stays as the characters typed.
 */
export function parseInline(text, style = {}) {
  const spans = [];
  let plain = "";
  const flush = () => {
    if (plain) spans.push({ t: plain, ...style });
    plain = "";
  };
  let at = 0;
  while (at < text.length) {
    const rest = text.slice(at);
    let match;
    if (rest[0] === "\\" && rest.length > 1) {
      plain += rest[1];
      at += 2;
    } else if ((match = /^`([^`]+)`/.exec(rest))) {
      flush();
      spans.push({ t: match[1], ...style, c: 1 });
      at += match[0].length;
    } else if ((match = /^\*\*([^*]+(?:\*(?!\*)[^*]+)*)\*\*/.exec(rest))) {
      flush();
      spans.push(...parseInline(match[1], { ...style, b: 1 }));
      at += match[0].length;
    } else if ((match = /^\*([^*\s][^*]*)\*/.exec(rest))) {
      flush();
      spans.push(...parseInline(match[1], { ...style, i: 1 }));
      at += match[0].length;
    } else if ((match = /^\[([^\]]+)\]\(([^)\s]+)\)/.exec(rest))) {
      flush();
      spans.push(...parseInline(match[1], { ...style, to: match[2] }));
      at += match[0].length;
    } else {
      plain += rest[0];
      at += 1;
    }
  }
  flush();
  return spans;
}

const spansText = (spans) => spans.map((span) => span.t).join("");

function tableCells(line) {
  const inner = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  const cells = [];
  let cell = "";
  let code = false;
  for (let i = 0; i < inner.length; i++) {
    const c = inner[i];
    if (c === "\\" && inner[i + 1] === "|") {
      cell += "|";
      i++;
    } else if (c === "`") {
      code = !code;
      cell += c;
    } else if (c === "|" && !code) {
      cells.push(cell.trim());
      cell = "";
    } else {
      cell += c;
    }
  }
  cells.push(cell.trim());
  return cells;
}

/** The body of a topic as blocks. Headings get unique anchors. */
export function parseMarkdown(body, file = "") {
  const lines = body.replace(/\r\n?/g, "\n").split("\n");
  const blocks = [];
  const anchors = new Set();
  let i = 0;
  const isBlank = (line) => line.trim() === "";
  const startsBlock = (line) =>
    /^#{1,6} /.test(line) || /^- /.test(line) || /^\d+\. /.test(line) || /^\|/.test(line) || /^> ?/.test(line) || /^```/.test(line);

  while (i < lines.length) {
    const line = lines[i];
    if (isBlank(line)) {
      i++;
      continue;
    }
    let match;
    if ((match = /^(#{1,6}) +(.*)$/.exec(line))) {
      const level = match[1].length;
      if (level !== 2 && level !== 3) {
        throw new HelpError(`${file}: only ## and ### headings are supported (the title is the front matter): ${line}`);
      }
      const spans = parseInline(match[2].trim());
      const base = slug(spansText(spans)) || "section";
      let id = base;
      for (let n = 2; anchors.has(id); n++) id = `${base}-${n}`;
      anchors.add(id);
      blocks.push({ k: "h", l: level, id, s: spans });
      i++;
    } else if (/^```/.test(line)) {
      const code = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i])) code.push(lines[i++]);
      if (i >= lines.length) throw new HelpError(`${file}: code block is not closed`);
      i++;
      blocks.push({ k: "code", text: code.join("\n") });
    } else if (/^\|/.test(line)) {
      const rows = [];
      while (i < lines.length && /^\|/.test(lines[i])) rows.push(tableCells(lines[i++]));
      if (rows.length < 2 || !rows[1].every((cell) => /^:?-{3,}:?$/.test(cell))) {
        throw new HelpError(`${file}: a table needs a header row and a | --- | row: ${line}`);
      }
      const width = rows[0].length;
      for (const row of rows) {
        if (row.length !== width) throw new HelpError(`${file}: table row with ${row.length} cells, expected ${width}: ${row.join(" | ")}`);
      }
      blocks.push({
        k: "table",
        head: rows[0].map((cell) => parseInline(cell)),
        rows: rows.slice(2).map((row) => row.map((cell) => parseInline(cell))),
      });
    } else if (/^> ?/.test(line)) {
      const parts = [];
      while (i < lines.length && /^> ?/.test(lines[i])) parts.push(lines[i++].replace(/^> ?/, ""));
      let text = parts.join(" ").trim();
      let tone = "note";
      if ((match = /^(Note|Warning):\s*/.exec(text))) {
        tone = match[1].toLowerCase();
        text = text.slice(match[0].length);
      }
      blocks.push({ k: "note", tone, s: parseInline(text) });
    } else if (/^- /.test(line) || /^\d+\. /.test(line)) {
      const ordered = /^\d+\. /.test(line);
      const marker = ordered ? /^\d+\. +/ : /^- +/;
      const items = [];
      while (i < lines.length && marker.test(lines[i])) {
        let item = lines[i++].replace(marker, "");
        // A continuation line is indented.
        while (i < lines.length && /^ {2,}\S/.test(lines[i]) && !/^ *(- |\d+\. )/.test(lines[i])) item += " " + lines[i++].trim();
        items.push(parseInline(item.trim()));
      }
      blocks.push({ k: ordered ? "ol" : "ul", items });
    } else {
      const parts = [];
      while (i < lines.length && !isBlank(lines[i]) && !startsBlock(lines[i])) parts.push(lines[i++].trim());
      blocks.push({ k: "p", s: parseInline(parts.join(" ")) });
    }
  }
  return blocks;
}

/** The plain text of one block, as it is searched and shown in snippets. */
export function blockText(block) {
  switch (block.k) {
    case "h":
    case "p":
    case "note":
      return spansText(block.s);
    case "ul":
    case "ol":
      return block.items.map(spansText).join(" ");
    case "table":
      return block.rows.map((row) => row.map(spansText).filter(Boolean).join(": ")).join(" ");
    case "code":
      return block.text.replace(/\s+/g, " ");
    default:
      return "";
  }
}

/** The searchable parts of a topic: the introduction, then one per heading. */
export function topicParts(blocks) {
  const parts = [{ anchor: "", heading: "", text: [] }];
  for (const block of blocks) {
    if (block.k === "h") parts.push({ anchor: block.id, heading: spansText(block.s), text: [] });
    else parts[parts.length - 1].text.push(blockText(block));
  }
  return parts
    .map((part) => ({ ...part, text: part.text.join(" ").replace(/\s+/g, " ").trim() }))
    .filter((part, index) => index === 0 || part.text || part.heading);
}

function* allSpans(blocks) {
  for (const block of blocks) {
    if (block.s) yield* block.s;
    if (block.items) for (const item of block.items) yield* item;
    if (block.head) for (const cell of block.head) yield* cell;
    if (block.rows) for (const row of block.rows) for (const cell of row) yield* cell;
  }
}

/** Why a link target is wrong, or null when it is fine. `topics` maps id to its anchors. */
export function linkProblem(target, topics) {
  if (/^https:\/\/\S+$/.test(target)) return null;
  if (target.startsWith("topic:")) {
    const [id, anchor] = target.slice(6).split("#");
    const anchors = topics.get(id);
    if (!anchors) return `no topic with the id "${id}"`;
    if (anchor !== undefined && !anchors.has(anchor)) return `topic "${id}" has no heading "#${anchor}"`;
    return null;
  }
  if (target.startsWith("host:")) {
    return HOST_VIEWS.includes(target.slice(5)) ? null : `no host view "${target.slice(5)}"`;
  }
  if (target.startsWith("android:")) {
    return ANDROID_TARGETS.includes(target.slice(8)) ? null : `no Android target "${target.slice(8)}"`;
  }
  return "links must start with topic:, host:, android: or https://";
}

/** Every broken link of the given topics, as "file: message" lines. */
export function checkLinks(topics) {
  const anchors = new Map(
    topics.map((topic) => [topic.id, new Set(topic.blocks.filter((block) => block.k === "h").map((block) => block.id))]),
  );
  const problems = [];
  for (const topic of topics) {
    const targets = [...topic.links.map((link) => link.to)];
    for (const span of allSpans(topic.blocks)) if (span.to) targets.push(span.to);
    for (const target of targets) {
      const problem = linkProblem(target, anchors);
      if (problem) problems.push(`${topic.id}.md: link "${target}": ${problem}`);
    }
  }
  return problems;
}

/** Parses named sources ({ name, text }) into topics, sorted as they are listed. */
export function parseTopics(sources) {
  const topics = [];
  const seen = new Map();
  for (const { name, text } of sources) {
    const { meta, body } = parseFrontMatter(text, name);
    if (name.replace(/\.md$/, "") !== meta.id) throw new HelpError(`${name}: the id "${meta.id}" must match the file name`);
    if (seen.has(meta.id)) throw new HelpError(`${name}: id "${meta.id}" is also used by ${seen.get(meta.id)}`);
    seen.set(meta.id, name);
    if (!SECTIONS.includes(meta.section)) {
      throw new HelpError(`${name}: unknown section "${meta.section}" (known: ${SECTIONS.join(", ")})`);
    }
    topics.push({ ...meta, blocks: parseMarkdown(body, name) });
  }
  topics.sort(
    (a, b) => SECTIONS.indexOf(a.section) - SECTIONS.indexOf(b.section) || a.order - b.order || a.id.localeCompare(b.id, "en"),
  );
  return topics;
}

/** The bundle both apps read. Throws a HelpError that lists every broken link. */
export function buildBundle(sources, searchModule) {
  const topics = parseTopics(sources);
  const problems = checkLinks(topics);
  if (problems.length > 0) throw new HelpError("Broken links:\n  " + problems.join("\n  "));
  const index = searchModule.buildIndex(
    topics.map((topic) => ({
      title: topic.title,
      section: topic.section,
      keywords: topic.keywords,
      platforms: topic.platforms,
      parts: topicParts(topic.blocks),
    })),
  );
  return { version: 1, sections: SECTIONS.filter((section) => topics.some((topic) => topic.section === section)), topics, index };
}

/** JSON with one topic and one index entry per line, so changes read well in a diff. */
export function serialize(bundle) {
  const lines = (items) => items.map((item) => JSON.stringify(item)).join(",\n");
  return (
    "{\n" +
    `"version":${bundle.version},\n` +
    `"sections":${JSON.stringify(bundle.sections)},\n` +
    `"topics":[\n${lines(bundle.topics)}\n],\n` +
    `"index":{"entries":[\n${lines(bundle.index.entries)}\n],\n` +
    `"tokens":${JSON.stringify(bundle.index.tokens)},\n` +
    `"postings":${JSON.stringify(bundle.index.postings)}}\n` +
    "}\n"
  );
}

export function readSources(dir = CONTENT_DIR) {
  return readdirSync(dir)
    .filter((name) => name.endsWith(".md") && !name.startsWith("_"))
    .sort()
    .map((name) => ({ name, text: readFileSync(join(dir, name), "utf8") }));
}

/**
 * Titles of Android settings that the matching reference page does not mention. A hint for
 * whoever adds a setting, not an error: the settings change more often than the pages.
 */
export function settingsCoverage(topics, resDir = ANDROID_RES) {
  const pages = {
    "prefs_connection.xml": "settings-connection",
    "prefs_display.xml": "settings-display",
    "prefs_input.xml": "settings-input",
    "prefs_pen.xml": "settings-pen",
    "prefs_advanced.xml": "settings-advanced",
    "prefs_about.xml": "settings-about",
  };
  const valuesDir = join(resDir, "values");
  if (!existsSync(valuesDir)) return [];
  const strings = new Map();
  for (const name of readdirSync(valuesDir).filter((file) => /^strings.*\.xml$/.test(file))) {
    for (const match of readFileSync(join(valuesDir, name), "utf8").matchAll(/<string name="([^"]+)"[^>]*>([\s\S]*?)<\/string>/g)) {
      strings.set(match[1], match[2].replace(/\\'/g, "'").replace(/\s+/g, " ").trim());
    }
  }
  const loose = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
  const missing = [];
  for (const [file, id] of Object.entries(pages)) {
    const path = join(resDir, "xml", file);
    const topic = topics.find((item) => item.id === id);
    if (!existsSync(path) || !topic) continue;
    const page = loose(topic.blocks.map(blockText).join(" "));
    for (const match of readFileSync(path, "utf8").matchAll(/<(?!PreferenceCategory|PreferenceScreen)[\w.]+\s[^>]*?android:title="@string\/(\w+)"/g)) {
      const title = strings.get(match[1]);
      if (title && !page.includes(loose(title))) missing.push(`${id}: "${title}" (${file})`);
    }
  }
  return missing;
}

async function main() {
  const check = process.argv.includes("--check");
  const searchModule = await loadSearch();
  let bundle;
  try {
    bundle = buildBundle(readSources(), searchModule);
  } catch (error) {
    if (error instanceof HelpError) {
      console.error(error.message);
      process.exit(1);
    }
    throw error;
  }
  const text = serialize(bundle);
  if (check) {
    const stale = [HOST_OUT, ANDROID_OUT].filter((path) => !existsSync(path) || readFileSync(path, "utf8") !== text);
    if (stale.length > 0) {
      console.error("Out of date, run `npm run help` in pc/:\n  " + stale.join("\n  "));
      process.exit(1);
    }
    console.log("Help bundles are up to date.");
    return;
  }
  for (const path of [HOST_OUT, ANDROID_OUT]) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
  }
  const headings = bundle.topics.reduce((sum, topic) => sum + topic.blocks.filter((block) => block.k === "h").length, 0);
  console.log(
    `${bundle.topics.length} topics, ${headings} headings, ${bundle.index.entries.length} search entries, ` +
      `${bundle.index.tokens.length} tokens, ${(Buffer.byteLength(text) / 1024).toFixed(0)} KiB`,
  );
  console.log("  " + HOST_OUT);
  console.log("  " + ANDROID_OUT);
  const missing = settingsCoverage(bundle.topics);
  if (missing.length > 0) {
    console.log(`\nAndroid settings not mentioned on their reference page (${missing.length}):`);
    for (const line of missing) console.log("  " + line);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await main();
}
