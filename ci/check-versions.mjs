#!/usr/bin/env node
// Checks that every file carrying the project version agrees, and that the version follows
// the scheme in agents.md: 0.YY.N, with the Android versionCode equal to YY * 100 + N.
//
//   node ci/check-versions.mjs                 print each file's version, exit 1 on a mismatch
//   node ci/check-versions.mjs --print         print only the version (for scripts)
//   node ci/check-versions.mjs --expect 0.26.2 also require that exact version (tag builds)
//
// When GITHUB_OUTPUT is set, writes `version`, `yy`, `n` and `version_code` to it.
// Uses only Node built-ins.

import { appendFileSync, existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(repo, path), "utf8");

/** The `version = "..."` line of the [package] table of a Cargo.toml. */
function cargoPackageVersion(text) {
  const table = /^\[package\]\s*$([\s\S]*?)(?=^\[|\s*$(?![\s\S]))/m.exec(text);
  const match = table && /^version\s*=\s*"([^"]+)"/m.exec(table[1]);
  return match ? match[1] : null;
}

/** The version a Cargo.lock records for one package of the workspace itself. */
function cargoLockVersion(text, name) {
  const pattern = new RegExp(`\\[\\[package\\]\\]\\s*name = "${name}"\\s*version = "([^"]+)"`);
  const match = pattern.exec(text);
  return match ? match[1] : null;
}

function cargoPackageName(text) {
  const table = /^\[package\]\s*$([\s\S]*?)(?=^\[|\s*$(?![\s\S]))/m.exec(text);
  const match = table && /^name\s*=\s*"([^"]+)"/m.exec(table[1]);
  return match ? match[1] : null;
}

// Files that agents.md says must share one version. `required: false` entries are checked
// only when the file exists.
const sources = [];
const add = (file, what, value, required = true) => sources.push({ file, what, value, required });

const gradle = read("android/app/build.gradle");
const versionName = /^\s*versionName\s+["']([^"']+)["']/m.exec(gradle);
const versionCode = /^\s*versionCode\s+(\d+)/m.exec(gradle);
add("android/app/build.gradle", "versionName", versionName ? versionName[1] : null);

add("pc/package.json", "version", JSON.parse(read("pc/package.json")).version ?? null);
add(
  "pc/src-tauri/tauri.conf.json",
  "package.version",
  JSON.parse(read("pc/src-tauri/tauri.conf.json")).package?.version ?? null
);

for (const crate of ["pc/src-tauri", "pc/usb-accessory", "pc/ud-link"]) {
  const manifest = read(`${crate}/Cargo.toml`);
  add(`${crate}/Cargo.toml`, "[package] version", cargoPackageVersion(manifest));
  // A stale lock file makes every `cargo --locked` command fail, so it is checked as well.
  const lock = `${crate}/Cargo.lock`;
  if (existsSync(join(repo, lock))) {
    const name = cargoPackageName(manifest);
    add(lock, `${name} entry`, name ? cargoLockVersion(read(lock), name) : null);
  }
}

// The host's lock file also records the version of the USB library it depends on by path.
if (existsSync(join(repo, "pc/src-tauri/Cargo.lock"))) {
  add(
    "pc/src-tauri/Cargo.lock",
    "uberdisplay-usb-accessory entry",
    cargoLockVersion(read("pc/src-tauri/Cargo.lock"), "uberdisplay-usb-accessory")
  );
}

if (existsSync(join(repo, "pc/package-lock.json"))) {
  const lock = JSON.parse(read("pc/package-lock.json"));
  add("pc/package-lock.json", "version", lock.version ?? null);
  add("pc/package-lock.json", 'packages[""].version', lock.packages?.[""]?.version ?? null);
}

const args = process.argv.slice(2);
const quiet = args.includes("--print");
const expectIndex = args.indexOf("--expect");
const expected = expectIndex >= 0 ? (args[expectIndex + 1] ?? "").replace(/^v/, "") : null;

const problems = [];
const reference = sources[0].value;

for (const source of sources) {
  if (source.value === null) {
    problems.push(`${source.file}: could not read ${source.what}`);
  } else if (source.value !== reference) {
    problems.push(`${source.file}: ${source.what} is ${source.value}, but ${sources[0].file} says ${reference}`);
  }
}

let yy = null;
let n = null;
const scheme = /^0\.(\d{2})\.([1-9]\d*)$/.exec(reference ?? "");
if (!scheme) {
  problems.push(`version "${reference}" does not match 0.YY.N (two-digit year, N counted from 1)`);
} else {
  yy = Number(scheme[1]);
  n = Number(scheme[2]);
  if (n > 99) {
    problems.push(`N is ${n}; versionCode = YY * 100 + N only stays ordered up to N = 99`);
  }
  const wantCode = yy * 100 + n;
  if (!versionCode) {
    problems.push("android/app/build.gradle: could not read versionCode");
  } else if (Number(versionCode[1]) !== wantCode) {
    problems.push(
      `android/app/build.gradle: versionCode is ${versionCode[1]}, expected ${wantCode} (YY * 100 + N for ${reference})`
    );
  }
}

if (expected !== null && expected !== reference) {
  problems.push(`expected version ${expected} (from the tag or input), but the files say ${reference}`);
}

if (quiet && problems.length === 0) {
  console.log(reference);
} else if (!quiet) {
  const width = Math.max(...sources.map((s) => s.file.length + s.what.length + 2));
  for (const source of sources) {
    console.log(`${`${source.file}  ${source.what}`.padEnd(width + 2)}${source.value}`);
  }
  console.log(`${"android/app/build.gradle  versionCode".padEnd(width + 2)}${versionCode ? versionCode[1] : "?"}`);
}

if (problems.length > 0) {
  console.error("\nVersion check failed:");
  for (const problem of problems) {
    console.error(`  - ${problem}`);
  }
  process.exit(1);
}

if (!quiet) {
  console.log(`\nAll ${sources.length} version entries agree on ${reference} (versionCode ${yy * 100 + n}).`);
}

if (process.env.GITHUB_OUTPUT) {
  appendFileSync(
    process.env.GITHUB_OUTPUT,
    `version=${reference}\nyy=${yy}\nn=${n}\nversion_code=${yy * 100 + n}\n`
  );
}
