#!/usr/bin/env node
// Generates the list of third-party work used across UberDisplay.
//
//   node scripts/third-party.mjs        (or: npm run third-party, from pc/)
//
// Writes two files from the same data:
//   pc/app/about/third-party.json   imported by the host's About view
//   pc/THIRD_PARTY.md               human-readable; the Android app bundles it, so it
//                                   lists everything except the Android app's own parts
//
// Nothing here is typed by hand. Sources:
//   Rust crates    `cargo metadata` in pc/src-tauri, resolved for one target platform
//   npm packages   pc/package.json + pc/package-lock.json, production dependencies only,
//                  licence from each installed package's own package.json
//   Fonts          docs/fonts/CREDITS.md
//   Artwork        docs/art/CREDITS.md
//   Android app    android/app/src/main/assets/about/libraries.json (written by
//                  android/tools/gen_libraries.py), else android/THIRD_PARTY.md; the group
//                  is left out when neither exists
//   Project        license.md, readme.md (public links), pc/src-tauri/tauri.conf.json
//
// Licences are copied exactly as the package metadata states them. A package with no
// licence field is reported as "not stated".
//
// Needs cargo and rustc on PATH. Uses only Node built-ins.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const pcDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoDir = resolve(pcDir, "..");
const tauriDir = join(pcDir, "src-tauri");
const NOT_STATED = "not stated";

const read = (path) => readFileSync(path, "utf8");
const readJson = (path) => JSON.parse(read(path));
const byName = (a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en");

/** A link worth showing: an http(s) address, as given. Anything else is dropped. */
const webUrl = (value) => (typeof value === "string" && /^https?:\/\//.test(value) ? value : null);

// ---- Rust crates ------------------------------------------------------------------------

function rustTarget() {
  if (process.env.UBERDISPLAY_TARGET) {
    return process.env.UBERDISPLAY_TARGET;
  }
  const info = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const host = /^host:\s*(\S+)/m.exec(info);
  if (!host) {
    throw new Error("Could not read the host target from `rustc -vV`.");
  }
  return host[1];
}

function rustCrates(target) {
  const raw = execFileSync(
    "cargo",
    ["metadata", "--format-version", "1", "--locked", "--filter-platform", target],
    { cwd: tauriDir, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 }
  );
  const metadata = JSON.parse(raw);
  const packages = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const rootId = metadata.resolve.root;
  if (!rootId) {
    throw new Error("cargo metadata reported no root package.");
  }

  // Normal and build dependencies ship in, or build, the host. Dev-only ones do not.
  const shipped = (dep) => dep.dep_kinds.some((kind) => kind.kind === null || kind.kind === "build");
  const kindOf = (dep) =>
    dep.dep_kinds.some((kind) => kind.kind === null) ? "runtime" : "build";

  const direct = new Map();
  for (const dep of nodes.get(rootId).deps.filter(shipped)) {
    direct.set(dep.pkg, kindOf(dep));
  }

  const seen = new Set([rootId]);
  const queue = [rootId];
  while (queue.length > 0) {
    const node = nodes.get(queue.pop());
    for (const dep of node.deps.filter(shipped)) {
      if (!seen.has(dep.pkg)) {
        seen.add(dep.pkg);
        queue.push(dep.pkg);
      }
    }
  }
  seen.delete(rootId);

  const describe = (id) => {
    const pkg = packages.get(id);
    return {
      name: pkg.name,
      version: pkg.version,
      license: pkg.license ?? (pkg.license_file ? `see ${pkg.license_file} in the crate` : NOT_STATED),
      url: webUrl(pkg.repository) ?? webUrl(pkg.homepage),
      // Crates that are part of this repository rather than published ones
      local: pkg.source === null,
    };
  };

  const root = packages.get(rootId);
  return {
    root: { name: root.name, version: root.version },
    direct: [...direct.entries()].map(([id, kind]) => ({ ...describe(id), kind })).sort(byName),
    transitive: [...seen].filter((id) => !direct.has(id)).map(describe).sort(byName),
  };
}

// ---- npm packages -----------------------------------------------------------------------

/** The licence a package.json states: the `license` field, or the legacy `licenses` list. */
function npmLicense(manifest) {
  if (!manifest) {
    return null;
  }
  const one = (value) => (typeof value === "string" ? value : value?.type ?? null);
  if (manifest.license) {
    return one(manifest.license);
  }
  if (Array.isArray(manifest.licenses) && manifest.licenses.length > 0) {
    return manifest.licenses.map(one).filter(Boolean).join(" OR ") || null;
  }
  return null;
}

function npmPackages() {
  const manifest = readJson(join(pcDir, "package.json"));
  const lock = readJson(join(pcDir, "package-lock.json"));
  const directNames = new Set(Object.keys(manifest.dependencies ?? {}));
  const direct = [];
  const transitive = [];

  for (const [path, entry] of Object.entries(lock.packages ?? {})) {
    // "" is this project; `dev` marks packages reachable only from devDependencies.
    if (path === "" || entry.dev || entry.link) {
      continue;
    }
    const name = entry.name ?? path.slice(path.lastIndexOf("node_modules/") + "node_modules/".length);
    const installedManifest = join(pcDir, path, "package.json");
    const installed = existsSync(installedManifest) ? readJson(installedManifest) : null;
    const repository = installed?.repository;
    const item = {
      name,
      version: entry.version,
      // The installed package's own metadata first; a package not installed on this
      // machine (another platform's optional binary) falls back to the lockfile's copy.
      license: npmLicense(installed) ?? npmLicense(entry) ?? NOT_STATED,
      url:
        webUrl((typeof repository === "string" ? repository : repository?.url)?.replace(/^git\+/, "").replace(/\.git$/, "")) ??
        webUrl(installed?.homepage),
      optional: Boolean(entry.optional),
    };
    const isDirect = directNames.has(name) && path === `node_modules/${name}`;
    (isDirect ? direct : transitive).push(item);
  }

  return { direct: direct.sort(byName), transitive: transitive.sort(byName) };
}

// ---- Markdown tables (fonts, artwork, Android) ------------------------------------------

/** Every pipe table in a Markdown document, as { headers, rows } with cells as text. */
function markdownTables(markdown) {
  const tables = [];
  let current = null;
  const cells = (line) =>
    line
      .trim()
      .replace(/^\||\|$/g, "")
      .split("|")
      .map((cell) => cell.trim());
  const lines = markdown.split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    if (!line.trim().startsWith("|")) {
      current = null;
      continue;
    }
    if (!current) {
      const divider = lines[index + 1] ?? "";
      if (!/^\s*\|?\s*:?-{3,}/.test(divider)) {
        continue;
      }
      current = { headers: cells(line), rows: [] };
      tables.push(current);
      index++;
      continue;
    }
    current.rows.push(cells(line));
  }
  return tables;
}

/** `[text](target)` -> text, and backticks removed. */
const plain = (cell) => cell.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/`/g, "");

function fonts() {
  const path = join(repoDir, "docs", "fonts", "CREDITS.md");
  const markdown = read(path);
  const [table] = markdownTables(markdown);
  if (!table) {
    throw new Error(`No table found in ${path}`);
  }
  const licence = /SIL Open Font License, Version \d+(?:\.\d+)*/.exec(markdown.replace(/\s+/g, " "));
  return table.rows.map((row) => ({
    name: plain(row[0]),
    usedFor: plain(row[1]),
    license: licence ? licence[0] : NOT_STATED,
    licenseFile: plain(row[2]),
    files: plain(row[3]),
  }));
}

function artwork() {
  const path = join(repoDir, "docs", "art", "CREDITS.md");
  const markdown = read(path);
  const [table] = markdownTables(markdown);
  if (!table) {
    throw new Error(`No table found in ${path}`);
  }
  const prose = markdown
    .split(/\r?\n\r?\n/)
    .map((block) => block.replace(/\s+/g, " ").trim())
    .filter((block) => block && !block.startsWith("#") && !block.startsWith("|"));
  return {
    statement: prose[prose.length - 1] ?? "",
    works: table.rows.map((row) => ({
      file: plain(row[0]),
      artist: plain(row[1]),
      title: plain(row[2]),
      date: plain(row[3]),
    })),
  };
}

/**
 * The Android app's components, when the Android build has produced them.
 * Preferred: android/app/src/main/assets/about/libraries.json, written by
 * android/tools/gen_libraries.py: { libraries: [...], bundled: [...] } with
 * { name, id, version, license } entries. Otherwise the tables of android/THIRD_PARTY.md,
 * read by their column headers. Returns null when neither file exists.
 */
function android() {
  const jsonRelative = "android/app/src/main/assets/about/libraries.json";
  const jsonPath = join(repoDir, ...jsonRelative.split("/"));
  const markdownPath = join(repoDir, "android", "THIRD_PARTY.md");
  if (existsSync(jsonPath)) {
    const file = readJson(jsonPath);
    const entry = (bundled) => (item) => ({
      name: String(item.name ?? item.id ?? ""),
      id: String(item.id ?? ""),
      version: String(item.version ?? ""),
      license: item.license || NOT_STATED,
      url: webUrl(item.url),
      bundled,
    });
    const libraries = [
      ...(Array.isArray(file) ? file : file.libraries ?? []).map(entry(false)),
      ...(file.bundled ?? []).map(entry(true)),
    ];
    return { source: jsonRelative, libraries: libraries.sort(byName) };
  }
  if (existsSync(markdownPath)) {
    const libraries = [];
    for (const table of markdownTables(read(markdownPath))) {
      const find = (pattern) => table.headers.findIndex((header) => pattern.test(header));
      const nameAt = find(/name|library|artifact|package|module|component/i);
      const versionAt = find(/version/i);
      const licenseAt = find(/licen[sc]e/i);
      if (nameAt < 0) {
        continue;
      }
      for (const row of table.rows) {
        libraries.push({
          name: plain(row[nameAt] ?? ""),
          id: "",
          version: versionAt >= 0 ? plain(row[versionAt] ?? "") : "",
          license: (licenseAt >= 0 && plain(row[licenseAt] ?? "")) || NOT_STATED,
          url: null,
          bundled: false,
        });
      }
    }
    return { source: "android/THIRD_PARTY.md", libraries: libraries.sort(byName) };
  }
  return null;
}

// ---- Project ----------------------------------------------------------------------------

function project() {
  const config = readJson(join(tauriDir, "tauri.conf.json"));
  const readme = read(join(repoDir, "readme.md"));
  // Only URLs the readme itself gives. The repository address is the common prefix of its
  // GitHub links; the documentation address is its GitHub Pages link.
  const repository = /https:\/\/github\.com\/[\w.-]+\/[\w.-]+(?=[/)\s])/.exec(readme);
  const documentation = /https:\/\/[\w-]+\.github\.io\/[\w.-]+\//.exec(readme);
  const licenseText = read(join(repoDir, "license.md")).replace(/\r\n/g, "\n").trim();
  return {
    name: `${config.package.productName} Host`,
    version: config.package.version,
    license: licenseText.split("\n")[0].trim(),
    licenseText,
    links: [
      documentation ? { label: "Documentation", url: documentation[0] } : null,
      repository ? { label: "Source code", url: repository[0] } : null,
    ].filter(Boolean),
  };
}

// ---- Output -----------------------------------------------------------------------------

const target = rustTarget();
const data = {
  project: project(),
  rust: { target, ...rustCrates(target) },
  npm: npmPackages(),
  fonts: fonts(),
  artwork: artwork(),
  android: android(),
};

const cell = (value) => String(value ?? "").replace(/\|/g, "\\|");
const table = (headers, rows) =>
  [
    `| ${headers.join(" | ")} |`,
    `| ${headers.map(() => "---").join(" | ")} |`,
    ...rows.map((row) => `| ${row.map(cell).join(" | ")} |`),
  ].join("\n");
const libraryRows = (items) => items.map((item) => [item.name, item.version, item.license]);

const md = [];
md.push("# Third-party work in UberDisplay");
md.push(
  "Generated by `pc/scripts/third-party.mjs`; do not edit by hand. Regenerate with `npm run third-party` in `pc/`."
);
md.push(
  `Licences are stated exactly as each package's own metadata gives them; "${NOT_STATED}" means the metadata has no licence field.`
);
md.push(`${data.project.name} ${data.project.version} is released under the ${data.project.license}.`);

md.push("## Windows host: Rust crates");
md.push(
  `From \`cargo metadata\` in \`pc/src-tauri\`, resolved for \`${data.rust.target}\`. Runtime and build dependencies; development-only crates are left out.`
);
md.push(`### Direct dependencies (${data.rust.direct.length})`);
md.push(
  table(
    ["Crate", "Version", "Licence", "Used at"],
    data.rust.direct.map((item) => [item.name, item.version, item.license, item.local ? `${item.kind}, in this repository` : item.kind])
  )
);
md.push(`### Transitive dependencies (${data.rust.transitive.length})`);
md.push(table(["Crate", "Version", "Licence"], libraryRows(data.rust.transitive)));

md.push("## Windows host: npm packages");
md.push(
  "From `pc/package.json` and `pc/package-lock.json`: production dependencies only. Packages marked optional are platform-specific binaries, installed only on the platform they name."
);
md.push(`### Direct dependencies (${data.npm.direct.length})`);
md.push(table(["Package", "Version", "Licence"], libraryRows(data.npm.direct)));
md.push(`### Transitive dependencies (${data.npm.transitive.length})`);
md.push(
  table(
    ["Package", "Version", "Licence", "Note"],
    data.npm.transitive.map((item) => [item.name, item.version, item.license, item.optional ? "optional" : ""])
  )
);

md.push("## Fonts");
md.push(
  table(
    ["Typeface", "Used for", "Licence", "Licence text"],
    data.fonts.map((font) => [font.name, font.usedFor, font.license, font.licenseFile])
  )
);

md.push("## Artwork");
md.push(data.artwork.statement);
md.push(
  table(
    ["Artist", "Title", "Date", "File"],
    data.artwork.works.map((work) => [work.artist, work.title, work.date, work.file])
  )
);

// The Android app bundles this file next to its own list, so its components are not
// repeated here; the host's About view shows both from the JSON.
if (data.android) {
  md.push("## Android app");
  md.push(
    `The Android app's ${data.android.libraries.length} components are listed in \`${data.android.source}\`, and in the host's About view.`
  );
}

const jsonPath = join(pcDir, "app", "about", "third-party.json");
const mdPath = join(pcDir, "THIRD_PARTY.md");
writeFileSync(jsonPath, `${JSON.stringify(data, null, 2)}\n`);
writeFileSync(mdPath, `${md.join("\n\n")}\n`);

console.log(`Rust (${target}): ${data.rust.direct.length} direct, ${data.rust.transitive.length} transitive`);
console.log(`npm: ${data.npm.direct.length} direct, ${data.npm.transitive.length} transitive`);
console.log(`Fonts: ${data.fonts.length}, artworks: ${data.artwork.works.length}`);
console.log(`Android: ${data.android ? `${data.android.libraries.length} from ${data.android.source}` : "no data file, group omitted"}`);
console.log(`Wrote ${jsonPath}`);
console.log(`Wrote ${mdPath}`);
