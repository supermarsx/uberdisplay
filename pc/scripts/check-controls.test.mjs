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
