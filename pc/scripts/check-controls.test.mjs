// Fails when a view uses a form control the browser would draw in its own style.
//
// Dropdowns go through `Select` (app/components/Select.tsx); tick boxes, switches, radios and
// sliders through the components in app/components/ui.tsx. Run: npm run controls:test
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const APP = join(dirname(fileURLToPath(import.meta.url)), "..", "app");

/** The only files that may hold the native elements: the shared components themselves. */
const SHARED = new Set(["components/ui.tsx", "components/Select.tsx"]);

const RULES = [
  { what: "a native <select>", pattern: /<select[\s>]/ },
  { what: "a native <option>", pattern: /<option[\s>]/ },
  { what: "a native <datalist>", pattern: /<datalist[\s>]/ },
  { what: 'a raw type="checkbox" input', pattern: /type=["']checkbox["']/ },
  { what: 'a raw type="range" input', pattern: /type=["']range["']/ },
];

function sources(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      return sources(path);
    }
    return /\.(tsx|ts)$/.test(entry.name) ? [path] : [];
  });
}

/** Radios may be written out only as the plates of a `.segmented` group, which are themed. */
function rawRadios(text) {
  const found = [];
  const lines = text.split("\n");
  lines.forEach((line, index) => {
    if (!/type=["']radio["']/.test(line)) {
      return;
    }
    const before = lines.slice(Math.max(0, index - 8), index).join("\n");
    if (!/className="segmented/.test(before)) {
      found.push(index + 1);
    }
  });
  return found;
}

test("no view uses a browser-styled control", () => {
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    if (SHARED.has(name)) {
      continue;
    }
    const text = readFileSync(path, "utf8");
    text.split("\n").forEach((line, index) => {
      for (const rule of RULES) {
        if (rule.pattern.test(line)) {
          problems.push(`${name}:${index + 1} has ${rule.what}`);
        }
      }
    });
    for (const line of rawRadios(text)) {
      problems.push(`${name}:${line} has a raw type="radio" input outside a segmented group`);
    }
  }
  assert.deepEqual(problems, [], `Use the shared components instead:\n${problems.join("\n")}`);
});

test("the check itself notices a native control", () => {
  assert.ok(RULES[0].pattern.test('<select className="input">'));
  assert.ok(!RULES[0].pattern.test("<Select value={value} />"));
  assert.ok(!RULES[0].pattern.test("<SelectOption>"));
  assert.deepEqual(rawRadios('<div>\n<input type="radio" />\n</div>'), [2]);
  assert.deepEqual(rawRadios('<div className="segmented">\n<label>\n<input type="radio" />'), []);
});

// ---- Tabs: one shared component -----------------------------------------------------------

test("tabs are only drawn by the shared Tabs component", () => {
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    if (name === "components/Tabs.tsx") {
      continue;
    }
    readFileSync(path, "utf8")
      .split("\n")
      .forEach((line, index) => {
        if (/role=["'](tab|tablist|tabpanel)["']/.test(line)) {
          problems.push(`${name}:${index + 1} draws its own tab`);
        }
      });
  }
  assert.deepEqual(problems, [], `Use Tabs from components/Tabs.tsx instead:\n${problems.join("\n")}`);
});

// ---- Links: every internal address has a page --------------------------------------------

import { existsSync } from "node:fs";

const PUBLIC = join(APP, "..", "public");

/** Internal addresses a source file links or navigates to. */
function internalTargets(text) {
  const found = [];
  const patterns = [
    /href=["'](\/[^"']*)["']/g,
    /href=\{`(\/[^`$]*)/g,
    /href:\s*["'](\/[^"']*)["']/g,
    /\.(?:push|replace|prefetch)\(\s*["'`](\/[^"'`$]*)/g,
    /=>\s*`(\/[a-z][^`$]*)/g,
  ];
  text.split("\n").forEach((line, index) => {
    for (const pattern of patterns) {
      pattern.lastIndex = 0;
      let match;
      while ((match = pattern.exec(line)) !== null) {
        found.push({ target: match[1], line: index + 1 });
      }
    }
  });
  return found;
}

/** Whether an internal address is a page of the app or a file it ships. */
function resolves(target) {
  const path = target.split(/[?#]/)[0].replace(/\/+$/, "");
  if (path === "") {
    return existsSync(join(APP, "page.tsx"));
  }
  return existsSync(join(APP, ...path.split("/").filter(Boolean), "page.tsx")) || existsSync(join(PUBLIC, ...path.split("/").filter(Boolean)));
}

test("every internal link leads to a page that exists", () => {
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    for (const { target, line } of internalTargets(readFileSync(path, "utf8"))) {
      if (!resolves(target)) {
        problems.push(`${name}:${line} links to ${target}, which has no page`);
      }
    }
  }
  assert.deepEqual(problems, [], `Create the page before linking to it:\n${problems.join("\n")}`);
});

test("the link check finds links and notices a missing page", () => {
  assert.deepEqual(internalTargets('<Link href="/session">').map((found) => found.target), ["/session"]);
  assert.deepEqual(internalTargets("router.push(`/device?id=${id}`)").map((found) => found.target), ["/device?id="]);
  assert.deepEqual(internalTargets("const deviceHref = (id) => `/device?id=${id}`").map((found) => found.target), ["/device?id="]);
  assert.ok(resolves("/"));
  assert.ok(resolves("/device?id=abc#stream"));
  assert.ok(!resolves("/no-such-view"));
});
