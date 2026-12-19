#!/usr/bin/env node
// Checks the links between the repository's Markdown documents, offline.
//
//   node ci/check-md-links.mjs            check the default set (see `roots` below)
//   node ci/check-md-links.mjs a.md dir/  check the given files and folders instead
//
// For each `[text](target)` and `![alt](target)`:
//   - a relative target must exist in the repository (file or folder);
//   - `file.md#heading` and `#heading` must match a heading of that document;
//   - `topic:<id>` (the Help topics under docs/content) must name an existing topic.
// Web links (http, https, mailto) are listed in the summary but not fetched: CI should not
// fail because someone else's site is down. Uses only Node built-ins.

import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");

// Documents the project maintains. Vendored and generated Markdown is left out.
const roots = [
  "docs",
  "ci",
  "readme.md",
  "agents.md",
  "spec.md",
  "ios/README.md",
  "pc/usb-accessory",
  "pc/ud-link",
  "pc/windows-usb-driver",
  "pc/windows-vdd",
  "magisk",
  "diagnostics",
  ".github",
];
const skipDirs = new Set(["node_modules", "target", "build", "out", ".git", ".next", ".gradle"]);

function collect(path, found) {
  if (!existsSync(path)) {
    return;
  }
  const stat = statSync(path);
  if (stat.isFile()) {
    if (path.toLowerCase().endsWith(".md")) {
      found.push(path);
    }
    return;
  }
  for (const entry of readdirSync(path, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!skipDirs.has(entry.name)) {
        collect(join(path, entry.name), found);
      }
    } else if (entry.name.toLowerCase().endsWith(".md")) {
      found.push(join(path, entry.name));
    }
  }
}

/** Removes fenced and inline code so links inside examples are not checked. */
function withoutCode(text) {
  return text
    .replace(/^(```|~~~)[\s\S]*?^\1[^\n]*$/gm, (block) => block.replace(/[^\n]/g, " "))
    .replace(/`[^`\n]*`/g, (span) => " ".repeat(span.length));
}

/** GitHub's heading anchor: lower case, punctuation dropped, spaces to hyphens. */
function slug(heading) {
  return heading
    .trim()
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~]/g, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, "")
    .replace(/\s/g, "-");
}

const anchorCache = new Map();
function anchorsOf(path) {
  if (!anchorCache.has(path)) {
    const anchors = new Set();
    const counts = new Map();
    const text = withoutCode(readFileSync(path, "utf8"));
    for (const match of text.matchAll(/^#{1,6}\s+(.+?)\s*#*\s*$/gm)) {
      const base = slug(match[1]);
      const seen = counts.get(base) ?? 0;
      counts.set(base, seen + 1);
      anchors.add(seen === 0 ? base : `${base}-${seen}`);
    }
    for (const match of text.matchAll(/<a\s+(?:name|id)=["']([^"']+)["']/g)) {
      anchors.add(match[1]);
    }
    anchorCache.set(path, anchors);
  }
  return anchorCache.get(path);
}

// Help topics: docs/content/<file>.md, each with an `id:` in its front matter.
const topicDir = join(repo, "docs", "content");
const topicFiles = new Map();
if (existsSync(topicDir)) {
  for (const name of readdirSync(topicDir)) {
    if (!name.endsWith(".md")) {
      continue;
    }
    const front = /^---\n([\s\S]*?)\n---/.exec(readFileSync(join(topicDir, name), "utf8").replace(/\r\n/g, "\n"));
    const id = front && /^id:\s*(\S+)/m.exec(front[1]);
    if (id) {
      topicFiles.set(id[1], join(topicDir, name));
    }
  }
}

const inputs = process.argv.slice(2);
const files = [];
for (const root of inputs.length > 0 ? inputs : roots) {
  collect(resolve(repo, root), files);
}

const problems = [];
let checked = 0;
let external = 0;

for (const file of files) {
  const name = relative(repo, file).replace(/\\/g, "/");
  const text = withoutCode(readFileSync(file, "utf8").replace(/\r\n/g, "\n"));
  const lines = text.split("\n");

  for (let index = 0; index < lines.length; index += 1) {
    for (const match of lines[index].matchAll(/!?\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)/g)) {
      const target = match[1];
      const where = `${name}:${index + 1}`;

      if (/^(https?:|mailto:|tel:)/i.test(target)) {
        external += 1;
        continue;
      }
      checked += 1;

      if (target.startsWith("topic:")) {
        const [id, anchor] = target.slice("topic:".length).split("#");
        const topic = topicFiles.get(id);
        if (!topic) {
          problems.push(`${where}: no Help topic with id "${id}"`);
        } else if (anchor && !anchorsOf(topic).has(anchor)) {
          problems.push(`${where}: topic "${id}" has no heading "#${anchor}"`);
        }
        continue;
      }
      if (/^[a-z][a-z0-9+.-]*:/i.test(target)) {
        continue; // some other scheme (host:, android:, …) that only the apps understand
      }

      const [pathPart, anchor] = target.split("#");
      let decoded = pathPart;
      try {
        decoded = decodeURIComponent(pathPart);
      } catch {
        // keep the raw text
      }
      const destination = pathPart === "" ? file : resolve(dirname(file), decoded);

      if (!existsSync(destination)) {
        problems.push(`${where}: "${target}" does not exist`);
        continue;
      }
      if (anchor && destination.toLowerCase().endsWith(".md") && !anchorsOf(destination).has(anchor.toLowerCase())) {
        problems.push(`${where}: "${target}" has no such heading`);
      }
    }
  }
}

if (problems.length > 0) {
  console.error(`Broken links: ${problems.length}`);
  for (const problem of problems) {
    console.error(`  - ${problem}`);
  }
  process.exit(1);
}

console.log(
  `Links are fine: ${files.length} document(s), ${checked} local link(s) checked, ${external} web link(s) not fetched.`
);
