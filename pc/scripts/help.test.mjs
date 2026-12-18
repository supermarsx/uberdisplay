// Tests for the documentation generator and the host's search.
//   node --test scripts/help.test.mjs      (or: npm run help:test, from pc/)

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import {
  ANDROID_OUT,
  HOST_OUT,
  HelpError,
  buildBundle,
  checkLinks,
  linkProblem,
  loadSearch,
  parseFrontMatter,
  parseInline,
  parseMarkdown,
  parseTopics,
  readSources,
  serialize,
  slug,
  topicParts,
} from "./help.mjs";

const S = await loadSearch();
const bundle = buildBundle(readSources(), S);
const topicIds = (result) => result.hits.map((hit) => bundle.topics[hit.topic].id);
const find = (query, options) => S.search(bundle.index, bundle.topics, query, options);

const page = (id, body, extra = "") =>
  ({ name: `${id}.md`, text: `---\nid: ${id}\ntitle: ${id} title\nsection: Reference\norder: 1\nplatforms: both\n${extra}---\n${body}` });

// ---------- front matter ----------

test("front matter: fields, keywords and links", () => {
  const { meta, body } = parseFrontMatter(
    "---\nid: pen-test\ntitle: Pen: test\nsection: Using the device\norder: 70\nkeywords: pen, tip offset , \nplatforms: android\n" +
      "links: host:/input = Open Input; android:settings/pen = Open Pen settings\n---\nBody text\n",
    "pen-test.md",
  );
  assert.equal(meta.id, "pen-test");
  assert.equal(meta.title, "Pen: test", "a colon in the value belongs to the value");
  assert.equal(meta.order, 70);
  assert.deepEqual(meta.keywords, ["pen", "tip offset"]);
  assert.equal(meta.platforms, "android");
  assert.deepEqual(meta.links, [
    { to: "host:/input", label: "Open Input" },
    { to: "android:settings/pen", label: "Open Pen settings" },
  ]);
  assert.equal(body, "Body text\n");
});

test("front matter: Windows line endings and a byte order mark", () => {
  const { meta, body } = parseFrontMatter("\uFEFF---\r\nid: a\r\ntitle: A\r\nsection: Reference\r\norder: 1\r\nplatforms: both\r\n---\r\nText\r\n");
  assert.equal(meta.title, "A");
  assert.equal(body, "Text\n");
});

test("front matter: what is refused", () => {
  const base = { id: "a", title: "A", section: "Reference", order: "1", platforms: "both" };
  const make = (fields) => "---\n" + Object.entries(fields).map(([k, v]) => `${k}: ${v}`).join("\n") + "\n---\n";
  assert.throws(() => parseFrontMatter("No front matter"), HelpError);
  for (const key of Object.keys(base)) {
    const fields = { ...base };
    delete fields[key];
    assert.throws(() => parseFrontMatter(make(fields)), new RegExp(`missing: ${key}`));
  }
  assert.throws(() => parseFrontMatter(make({ ...base, id: "Not An Id" })), /id must be/);
  assert.throws(() => parseFrontMatter(make({ ...base, order: "first" })), /whole number/);
  assert.throws(() => parseFrontMatter(make({ ...base, platforms: "ios" })), /platforms must be/);
  assert.throws(() => parseFrontMatter(make(base).replace("title: A", "title: A\ntitle: B")), /given twice/);
  assert.throws(() => parseFrontMatter(make({ ...base, links: "host:/input" })), /target = label/);
});

// ---------- Markdown ----------

test("inline: bold, italic, code, links, and text that only looks like markup", () => {
  assert.deepEqual(parseInline("Tap **Menu** then `adb` or *wait*."), [
    { t: "Tap " },
    { t: "Menu", b: 1 },
    { t: " then " },
    { t: "adb", c: 1 },
    { t: " or " },
    { t: "wait", i: 1 },
    { t: "." },
  ]);
  assert.deepEqual(parseInline("See [**Pen** test](topic:pen-test#line-up-the-tip)."), [
    { t: "See " },
    { t: "Pen", to: "topic:pen-test#line-up-the-tip", b: 1 },
    { t: " test", to: "topic:pen-test#line-up-the-tip" },
    { t: "." },
  ]);
  assert.deepEqual(parseInline("2 * 3 and a [bracket] and <b>html</b>"), [{ t: "2 * 3 and a [bracket] and <b>html</b>" }]);
  assert.deepEqual(parseInline("`<addr-1>` stays"), [{ t: "<addr-1>", c: 1 }, { t: " stays" }]);
});

test("blocks: headings, lists, table, note, code", () => {
  const blocks = parseMarkdown(
    [
      "Intro line one",
      "line two.",
      "",
      "## Set up",
      "1. First",
      "2. Second",
      "",
      "- A",
      "- B",
      "",
      "| Setting | Default |",
      "| --- | --- |",
      "| Port | `1445` |",
      "| Pipe | a \\| b |",
      "",
      "> Warning: Not encrypted.",
      "",
      "```",
      "npm run help",
      "```",
      "### Set up",
    ].join("\n"),
  );
  assert.deepEqual(
    blocks.map((block) => block.k),
    ["p", "h", "ol", "ul", "table", "note", "code", "h"],
  );
  assert.deepEqual(blocks[0].s, [{ t: "Intro line one line two." }]);
  assert.equal(blocks[1].id, "set-up");
  assert.equal(blocks[7].id, "set-up-2", "a repeated heading gets its own anchor");
  assert.equal(blocks[7].l, 3);
  assert.equal(blocks[2].items.length, 2);
  assert.deepEqual(blocks[4].rows[0][1], [{ t: "1445", c: 1 }]);
  assert.deepEqual(blocks[4].rows[1][1], [{ t: "a | b" }]);
  assert.equal(blocks[5].tone, "warning");
  assert.deepEqual(blocks[5].s, [{ t: "Not encrypted." }]);
  assert.equal(blocks[6].text, "npm run help");
});

test("blocks: what is refused", () => {
  assert.throws(() => parseMarkdown("# Title"), /only ## and ###/);
  assert.throws(() => parseMarkdown("| a | b |\n| 1 | 2 |"), /header row/);
  assert.throws(() => parseMarkdown("| a | b |\n| --- | --- |\n| 1 |"), /cells/);
  assert.throws(() => parseMarkdown("```\nopen"), /not closed/);
});

test("slug and searchable parts", () => {
  assert.equal(slug("Wi-Fi & Ethernet: the Café"), "wi-fi-ethernet-the-cafe");
  const parts = topicParts(parseMarkdown("Intro.\n\n## One\nText one.\n\n| A | B |\n| --- | --- |\n| x | y |\n\n## Two\n- item"));
  assert.deepEqual(parts, [
    { anchor: "", heading: "", text: "Intro." },
    { anchor: "one", heading: "One", text: "Text one. x: y" },
    { anchor: "two", heading: "Two", text: "item" },
  ]);
});

// ---------- links ----------

test("links: every kind of target is checked", () => {
  const topics = new Map([["pen", new Set(["pressure"])]]);
  assert.equal(linkProblem("topic:pen", topics), null);
  assert.equal(linkProblem("topic:pen#pressure", topics), null);
  assert.match(linkProblem("topic:pencil", topics), /no topic/);
  assert.match(linkProblem("topic:pen#tilt", topics), /no heading/);
  assert.equal(linkProblem("host:/input", topics), null);
  assert.match(linkProblem("host:/nowhere", topics), /no host view/);
  assert.equal(linkProblem("android:settings/pen", topics), null);
  assert.match(linkProblem("android:settings/nope", topics), /no Android target/);
  assert.equal(linkProblem("https://example.org/a", topics), null);
  assert.match(linkProblem("http://example.org", topics), /must start with/);
  assert.match(linkProblem("javascript:alert(1)", topics), /must start with/);
});

test("links: a broken link stops the build and names the file", () => {
  const good = page("a", "See [B](topic:b#part).\n");
  const target = page("b", "## Part\nText.\n");
  assert.deepEqual(checkLinks(parseTopics([good, target])), []);
  assert.throws(() => buildBundle([page("a", "See [C](topic:c).\n"), target], S), /a\.md: link "topic:c": no topic/);
  assert.throws(() => buildBundle([page("a", "x\n", "links: host:/missing = Open\n"), target], S), /no host view/);
  assert.throws(() => buildBundle([{ ...good, name: "other.md" }, target], S), /must match the file name/);
  assert.throws(() => buildBundle([page("a", "x\n").text.replace("Reference", "Nowhere")].map((text) => ({ name: "a.md", text })), S), /unknown section/);
});

test("content: every link in docs/content points at a topic and heading that exist", () => {
  assert.deepEqual(checkLinks(bundle.topics), []);
  assert.ok(bundle.topics.length >= 40, "the documentation set is present");
  for (const topic of bundle.topics) {
    assert.ok(topic.blocks.length > 0, `${topic.id} has content`);
    assert.ok(topic.keywords.length > 0, `${topic.id} has keywords`);
  }
});

test("content: no exclamation marks and the remote device is called a device", () => {
  for (const { name, text: source } of readSources()) {
    // Search keywords may hold the words people type, "tablet" among them.
    const text = source.replace(/^keywords:.*$/m, "");
    assert.ok(!/!(?!\[)/.test(text.replace(/`[^`]*`/g, "")), `${name} has an exclamation mark`);
    // "Tablet port" is a label of the host and is quoted as it is shown.
    assert.ok(!/\btablets?\b/i.test(text.replace(/Tablet port/g, "")), `${name} says tablet`);
  }
});

test("content: the checked-in bundles match the sources", () => {
  const text = serialize(bundle);
  for (const path of [HOST_OUT, ANDROID_OUT]) {
    assert.ok(existsSync(path), `${path} exists`);
    assert.equal(readFileSync(path, "utf8"), text, `${path} is out of date: run npm run help`);
  }
  assert.deepEqual(JSON.parse(text).topics.length, bundle.topics.length, "the bundle is valid JSON");
});

// ---------- index ----------

test("tokens: folding, plurals, hyphens", () => {
  assert.deepEqual(S.tokenize("Wi-Fi Keys, Café S Pen"), ["wi", "fi", "wifi", "key", "cafe", "pen"]);
  assert.deepEqual(S.tokenize("s pen", 1), ["s", "pen"]);
  assert.equal(S.stem("press"), "press");
  assert.equal(S.stem("usb"), "usb");
  assert.equal(S.stem("settings"), "setting");
});

test("index: sorted tokens, postings in pairs, field boosts", () => {
  const index = S.buildIndex([
    { title: "Pen pressure", section: "Using", keywords: ["stylus"], platforms: "both", parts: [
      { anchor: "", heading: "", text: "The pen sends pressure. Pen, pen, pen, pen, pen, pen." },
      { anchor: "tilt", heading: "Tilt", text: "Angle of the stylus." },
    ] },
    { title: "Keyboard", section: "Using", keywords: [], platforms: "android", parts: [{ anchor: "", heading: "", text: "Keys and a pen." }] },
  ]);
  assert.deepEqual(index.tokens, [...index.tokens].sort());
  assert.equal(index.entries.length, 3);
  assert.deepEqual(index.entries[1], { t: 0, a: "tilt", h: "Tilt", x: "Angle of the stylus." });
  const weights = (token) => {
    const list = index.postings[index.tokens.indexOf(token)];
    assert.equal(list.length % 2, 0);
    return Object.fromEntries(list.map((value, i) => (i % 2 === 0 ? [value, list[i + 1]] : null)).filter(Boolean));
  };
  const pen = weights("pen");
  assert.equal(pen[0], S.WEIGHT_TITLE + S.WEIGHT_BODY + S.BODY_REPEAT_CAP, "title boost plus capped repeats");
  assert.equal(pen[1], S.WEIGHT_TITLE_ELSEWHERE, "the title also counts under each heading, less");
  assert.equal(pen[2], S.WEIGHT_BODY, "a body word alone");
  assert.equal(weights("tilt")[1], S.WEIGHT_HEADING + S.WEIGHT_TITLE_ELSEWHERE - S.WEIGHT_TITLE_ELSEWHERE, "heading boost");
  assert.equal(weights("stylu")[0], S.WEIGHT_KEYWORD, "keyword on the introduction");
  assert.equal(weights("stylu")[1], S.WEIGHT_KEYWORD_ELSEWHERE + S.WEIGHT_BODY, "keyword elsewhere plus the body word");
  assert.deepEqual(S.buildIndex([]), { entries: [], tokens: [], postings: [] });
});

// ---------- ranking ----------

test("search: an empty query finds nothing", () => {
  assert.deepEqual(find("").hits, []);
  assert.deepEqual(find("   ").hits, []);
  assert.deepEqual(find("?!").hits, []);
});

test("search: title and keywords outrank the body", () => {
  assert.equal(topicIds(find("battery"))[0], "battery");
  assert.equal(topicIds(find("pairing"))[0], "pairing");
  assert.equal(topicIds(find("macro"))[0], "macro-pad");
  assert.equal(topicIds(find("glossary"))[0], "glossary");
  assert.equal(topicIds(find("tethering"))[0], "usb-tethering");
});

test("search: prefixes match while typing", () => {
  for (const typed of ["tet", "teth", "tether", "tetherin"]) {
    assert.ok(topicIds(find(typed)).slice(0, 3).includes("usb-tethering"), typed);
  }
  assert.equal(topicIds(find("pair"))[0], "pairing");
  assert.ok(topicIds(find("diag")).slice(0, 2).includes("diagnostics"));
});

test("search: several words must all match, in any order", () => {
  const hits = find("pressure pen drawing");
  assert.equal(topicIds(hits)[0], "trouble-pen");
  assert.equal(hits.hits[0].anchor, "pen-pressure-does-not-work-in-a-drawing-application");
  assert.equal(topicIds(find("drawing pen pressure"))[0], "trouble-pen");
  const usb = find("usb not detected");
  assert.equal(topicIds(usb)[0], "trouble-usb");
  assert.equal(topicIds(find("black screen"))[0], "trouble-video");
  assert.equal(topicIds(find("orientation stuck"))[0], "trouble-video");
  assert.equal(find("orientation stuck").hits[0].anchor, "orientation-is-stuck");
  assert.ok(topicIds(find("not listening")).slice(0, 3).includes("trouble-connection"));
});

test("search: words that never occur together fall back to partial matches", () => {
  const hits = find("battery zzzzqqqq");
  assert.ok(hits.hits.length > 0);
  assert.equal(topicIds(hits)[0], "battery");
  assert.ok(hits.hits[0].score < find("battery").hits[0].score);
});

test("search: typing errors are forgiven when nothing matches exactly", () => {
  assert.equal(topicIds(find("tehtering"))[0], "usb-tethering", "two letters swapped");
  assert.equal(topicIds(find("batery"))[0], "battery", "a letter missing");
  assert.equal(topicIds(find("pairring"))[0], "pairing", "a letter too many");
  assert.equal(topicIds(find("glosary"))[0], "glossary");
  assert.ok(topicIds(find("presure pen")).slice(0, 3).includes("pen"));
  assert.deepEqual(find("qzxv").hits, [], "nonsense finds nothing");
  assert.ok(S.withinEdits("tehter", "tether", 1));
  assert.ok(!S.withinEdits("tether", "weather", 1));
});

test("search: Wi-Fi is found however it is written", () => {
  for (const typed of ["wifi", "wi-fi", "Wi Fi", "WIFI"]) {
    assert.ok(topicIds(find(typed)).slice(0, 3).includes("connect-network"), typed);
  }
  assert.ok(topicIds(find("s pen")).slice(0, 2).includes("pen"));
  assert.ok(topicIds(find("spen")).slice(0, 2).includes("pen"));
});

test("search: the platform filter keeps topics for both", () => {
  const all = topicIds(find("install"));
  assert.ok(all.includes("install-android") && all.includes("install-host"));
  const host = find("install", { platform: "host" });
  assert.ok(topicIds(host).includes("install-host"));
  assert.ok(!topicIds(host).includes("install-android"));
  assert.ok(host.hits.every((hit) => bundle.topics[hit.topic].platforms !== "android"));
  const device = find("install", { platform: "android" });
  assert.ok(topicIds(device).includes("install-android"));
  assert.ok(device.hits.every((hit) => bundle.topics[hit.topic].platforms !== "host"));
});

test("search: at most three results a topic, best first, within the limit", () => {
  const result = find("usb");
  const perTopic = {};
  for (const id of topicIds(result)) perTopic[id] = (perTopic[id] ?? 0) + 1;
  assert.ok(Object.values(perTopic).every((count) => count <= 3));
  assert.ok(result.hits.every((hit, i) => i === 0 || result.hits[i - 1].score >= hit.score));
  assert.equal(find("usb", { limit: 5 }).hits.length, 5);
});

test("snippets: the match is inside, marked, and cut at word boundaries", () => {
  const result = find("tethering address");
  const hit = result.hits[0];
  const value = S.snippet(bundle.index.entries[hit.entry].x, result.marks);
  assert.ok(value.text.length <= 180);
  assert.ok(value.ranges.length > 0);
  for (const [start, end] of value.ranges) {
    const word = S.fold(value.text.slice(start, end));
    assert.ok(word.startsWith("tether") || word.startsWith("address"), word);
  }
  const marks = { prefixes: ["wifi"], exact: [] };
  assert.deepEqual(S.highlight("Use Wi-Fi here", marks), [[4, 9]]);
  assert.deepEqual(S.highlight("Keys and Keyboard", { prefixes: ["key"], exact: [] }), [[0, 4], [9, 17]]);
  const long = "word ".repeat(100) + "needle " + "tail ".repeat(100);
  const cut = S.snippet(long, { prefixes: ["needle"], exact: [] });
  assert.ok(cut.text.startsWith("\u2026 ") && cut.text.endsWith(" \u2026"));
  assert.equal(cut.text.slice(cut.ranges[0][0], cut.ranges[0][1]), "needle");
  assert.deepEqual(S.snippet("Short text.", { prefixes: [], exact: [] }), { text: "Short text.", ranges: [] });
});

// ---------- speed ----------

test("speed: a keystroke on the full set stays far below one frame", () => {
  const queries = [
    "pen pressure not working in drawing apps", "usb not detected", "black screen", "orientation stuck",
    "tehtering adress", "wi-fi discovery announce", "keyboard layout numpad", "battery saver refresh rate",
    "settings sync profile", "virtual display driver", "s", "qzxvqzxv nothing", "allowed pcs approve block",
  ];
  const keystrokes = [];
  for (const query of queries) for (let length = 1; length <= query.length; length++) keystrokes.push(query.slice(0, length));
  const run = (query) => {
    const result = find(query);
    for (const hit of result.hits) S.snippet(bundle.index.entries[hit.entry].x, result.marks);
  };
  for (const query of keystrokes) run(query); // warm up
  let worst = 0;
  let worstQuery = "";
  const started = performance.now();
  const rounds = 5;
  for (let round = 0; round < rounds; round++) {
    for (const query of keystrokes) {
      const before = performance.now();
      run(query);
      const took = performance.now() - before;
      if (took > worst) {
        worst = took;
        worstQuery = query;
      }
    }
  }
  const mean = (performance.now() - started) / (rounds * keystrokes.length);
  console.log(
    `search + snippets over ${bundle.topics.length} topics, ${bundle.index.entries.length} entries, ${bundle.index.tokens.length} tokens: ` +
      `mean ${mean.toFixed(3)} ms, worst ${worst.toFixed(3)} ms ("${worstQuery}") over ${rounds * keystrokes.length} keystrokes`,
  );
  assert.ok(mean < 2, `mean ${mean} ms`);
  assert.ok(worst < 16, `worst ${worst} ms for "${worstQuery}"`);
});
