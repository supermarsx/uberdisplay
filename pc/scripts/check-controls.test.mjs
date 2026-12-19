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

// ---- Notices: one shared component ---------------------------------------------------------

/** Lines that draw an explanatory banner or state line by hand instead of using `Notice`. */
function handDrawnBanners(text) {
  const found = [];
  text.split("\n").forEach((line, index) => {
    if (/className=\{?["'`][^"'`]*\b(banner|state-line|notice)(?![\w-])/.test(line)) {
      found.push(index + 1);
    }
  });
  return found;
}

test("banners and status notices are drawn by the shared Notice component", () => {
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    if (name === "components/Notice.tsx") {
      continue;
    }
    for (const line of handDrawnBanners(readFileSync(path, "utf8"))) {
      problems.push(`${name}:${line} draws its own banner`);
    }
  }
  assert.deepEqual(problems, [], `Use Notice from components/Notice.tsx instead:\n${problems.join("\n")}`);
});

test("the notice check notices a hand-drawn banner", () => {
  assert.deepEqual(handDrawnBanners('<div className="banner warning" role="status">'), [1]);
  assert.deepEqual(handDrawnBanners('<div className={`state-line${ok ? " ok" : ""}`}>'), [1]);
  assert.deepEqual(handDrawnBanners('<Notice id="x" title="y" />\n<p className="note">'), []);
  assert.deepEqual(handDrawnBanners('<span className="notice-chip">'), []);
});

test("a dismissed notice comes back when its state changes", async () => {
  const source = readFileSync(join(APP, "components", "Notice.tsx"), "utf8");
  const body = source.slice(source.indexOf("export function isDismissed"), source.indexOf("function read("));
  const isDismissed = new Function(`${body.replace(/export /, "").replace(/: Stored \| null|: string|: boolean/g, "")}; return isDismissed;`)();
  assert.equal(isDismissed(null, "serviceMissing"), false);
  assert.equal(isDismissed({ state: "serviceMissing" }, "serviceMissing"), true);
  assert.equal(isDismissed({ state: "serviceMissing" }, "ready"), false);
  assert.equal(isDismissed({ forever: true }, "ready"), true);
});

// ---- Multiple choice: one shared component -------------------------------------------------

test("multiple-choice lists are only drawn by the shared MultiSelect", () => {
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    if (name === "components/MultiSelect.tsx") {
      continue;
    }
    readFileSync(path, "utf8")
      .split("\n")
      .forEach((line, index) => {
        if (/aria-multiselectable|<select[^>]*\bmultiple\b/.test(line)) {
          problems.push(`${name}:${index + 1} draws its own multiple-choice list`);
        }
      });
  }
  assert.deepEqual(problems, [], `Use MultiSelect from components/MultiSelect.tsx instead:\n${problems.join("\n")}`);
  // The input mode is chosen with it, not typed.
  const display = readFileSync(join(APP, "display", "page.tsx"), "utf8");
  assert.ok(display.includes("<InputModeSelect"), "the Display view chooses the input mode with InputModeSelect");
  assert.ok(!/value=\{form\.inputMode\}[^>]*className="input"|className="input"[^>]*value=\{form\.inputMode\}/.test(display));
});

test("the input mode keeps its stored values and reads older ones", async () => {
  const ts = (await import("typescript")).default;
  const source = readFileSync(join(APP, "lib", "inputMode.ts"), "utf8");
  const js = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2020 } }).outputText;
  const mode = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);
  assert.equal(mode.canonicalInputMode("Touch + Pen"), "Touch + Pen");
  assert.equal(mode.canonicalInputMode(""), "Touch + Pen");
  for (const [old, now] of [
    ["touch+pen", "Touch + Pen"],
    ["Pen, Touch", "Touch + Pen"],
    ["All", "Touch + Pen + Keyboard + Mouse and touchpad + Macros"],
    ["Touchpad", "Mouse and touchpad"],
    ["Macro pad", "Macros"],
    ["off", "None"],
  ]) {
    assert.equal(mode.canonicalInputMode(old), now, old);
  }
  // Every combination survives the round trip, and only "nothing" needs a note.
  for (let mask = 0; mask < 32; mask += 1) {
    const kinds = mode.INPUT_KINDS.filter((_, bit) => mask & (1 << bit));
    assert.deepEqual(mode.parseInputMode(mode.formatInputMode(kinds)), kinds);
    assert.equal(mode.inputModeNote(kinds) === null, kinds.length > 0);
  }
});

// ---- Action icons: one picture per action ------------------------------------------------

/** The action names of ACTION_ICONS with the drawing of each, as text. */
function actionIcons() {
  const source = readFileSync(join(APP, "components", "ActionIcons.tsx"), "utf8");
  const body = source.slice(source.indexOf("export const ACTION_ICONS"), source.indexOf("} satisfies"));
  const icons = new Map();
  const pattern = /^\s{2}(\w+): ([\s\S]*?),\n(?=\s{2}(?:\/\/|\w+:)|$)/gm;
  let match;
  while ((match = pattern.exec(`${body}\n`)) !== null) {
    icons.set(match[1], match[2].replace(/\s+/g, " ").trim());
  }
  return icons;
}

/** Per file: each action used with ActionIcon, and icon components drawn straight into a view. */
function iconUses(text) {
  const actions = [...text.matchAll(/<ActionIcon\s+action="(\w+)"/g)].map((match) => match[1]);
  const direct = [...text.matchAll(/ACTION_ICONS\.\w+|ACTION_ICONS\[/g)].map((match) => match[0]);
  return { actions, direct };
}

test("every action has a picture of its own", () => {
  const icons = actionIcons();
  assert.ok(icons.size >= 20, `found only ${icons.size} action icons`);
  const seen = new Map();
  for (const [action, drawing] of icons) {
    assert.ok(!seen.has(drawing), `${action} draws the same icon as ${seen.get(drawing)}`);
    seen.set(drawing, action);
  }
});

test("views name actions, not icons, and use only known actions", () => {
  const icons = actionIcons();
  const problems = [];
  for (const path of sources(APP)) {
    const name = relative(APP, path).split(sep).join("/");
    if (name === "components/ActionIcons.tsx") {
      continue;
    }
    const text = readFileSync(path, "utf8");
    const { actions, direct } = iconUses(text);
    for (const action of actions) {
      if (!icons.has(action)) {
        problems.push(`${name} uses an unknown action "${action}"`);
      }
    }
    for (const use of direct) {
      problems.push(`${name} draws ${use} directly; use <ActionIcon action=...>`);
    }
    if (/className="shield"/.test(text)) {
      problems.push(`${name} draws the old shield mark; use <ActionIcon action=... admin>`);
    }
  }
  assert.deepEqual(problems, [], problems.join("\n"));
});

test("the icon check reads the actions and their uses", () => {
  assert.deepEqual(iconUses('<ActionIcon action="install" admin />\n<ActionIcon action="remove" />').actions, ["install", "remove"]);
  assert.deepEqual(iconUses("{ACTION_ICONS.install}").direct, ["ACTION_ICONS.install"]);
  const icons = actionIcons();
  assert.ok(icons.has("install") && icons.has("displayAdd") && icons.has("signingAlert"));
});

// ---- Popovers and narrow columns ---------------------------------------------------------

/** The declaration blocks of a selector in globals.css, joined. */
function cssBlocks(css, selector) {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return [...css.matchAll(new RegExp(`(^|\\n)\\s*${escaped}\\s*\\{([^}]*)\\}`, "g"))].map((match) => match[2]).join("\n");
}

test("drop-down lists are drawn above the page, so no card or row can cut them off", () => {
  for (const file of ["Select.tsx", "MultiSelect.tsx"]) {
    const text = readFileSync(join(APP, "components", file), "utf8");
    assert.ok(text.includes("createPortal("), `${file} draws its list in a portal`);
    assert.ok(/document\.body/.test(text), `${file} portals to the document body (or the dialog it is in)`);
    assert.ok(/addEventListener\("resize"/.test(text) && /addEventListener\("scroll"/.test(text), `${file} follows scroll and resize`);
  }
  const css = readFileSync(join(APP, "globals.css"), "utf8");
  assert.match(cssBlocks(css, ".select-list"), /position:\s*fixed/);
  // Containers that hold drop-downs and wide controls never hide what spills over.
  for (const selector of [".card", ".srows", ".srow", ".srow-control", ".srow-below", ".setting-row", ".settings-card", ".select.multi .select-value"]) {
    assert.doesNotMatch(cssBlocks(css, selector), /overflow(-x|-y)?:\s*hidden/, `${selector} must not hide its overflow`);
  }
});
