#!/usr/bin/env node
// Works out which parts of the repository a change touches, so CI jobs for untouched parts
// can be skipped. Prints one `area=true|false` line per area and, when GITHUB_OUTPUT is
// set, writes the same lines there.
//
//   node ci/changed-areas.mjs <base> [<head>]   compare two commits (head defaults to HEAD)
//   node ci/changed-areas.mjs --all             report every area as changed
//   git diff --name-only A B | node ci/changed-areas.mjs --stdin
//
// Every area is reported as changed when the comparison cannot be made (no base commit,
// first push of a branch, shallow clone without the base), so a job is never skipped by
// mistake. Uses only Node built-ins.

import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync } from "node:fs";

// A change under any prefix (or to any exact file) marks the area as changed.
// `ci` matches everything that changes how the pipeline itself runs; it turns every area on.
const areas = {
  ci: [".github/workflows/", "ci/"],
  host_rust: ["pc/src-tauri/", "pc/usb-accessory/"],
  usb_accessory: ["pc/usb-accessory/"],
  ud_link: ["pc/ud-link/"],
  tls_diagnostic: ["diagnostics/tls-pq/"],
  host_ui: [
    "pc/app/",
    "pc/public/",
    "pc/scripts/",
    "pc/package.json",
    "pc/package-lock.json",
    "pc/tsconfig.json",
    "pc/next.config.js",
    "pc/postcss.config.js",
    "pc/.prettierrc.json",
    "pc/.prettierignore",
    // The built-in Help is generated from these.
    "docs/content/",
  ],
  android: ["android/", "libs/sonarpen-sdk/", "docs/content/", "pc/THIRD_PARTY.md"],
  ios: ["ios/"],
  drivers: ["pc/windows-usb-driver/", "pc/windows-vdd/"],
  docs: ["docs/", "spec.md", "readme.md", "agents.md", "ios/README.md", "magisk/", "pc/"],
  third_party: [
    "pc/src-tauri/Cargo.toml",
    "pc/src-tauri/Cargo.lock",
    "pc/usb-accessory/Cargo.toml",
    "pc/package.json",
    "pc/package-lock.json",
    "pc/scripts/third-party.mjs",
    "pc/THIRD_PARTY.md",
    "pc/app/about/third-party.json",
    "docs/fonts/CREDITS.md",
    "docs/art/CREDITS.md",
    "android/app/build.gradle",
    "android/app/src/main/assets/about/",
    "android/app/src/main/assets/licenses/",
    "android/tools/gen_libraries.py",
    "license.md",
  ],
  versions: [
    "android/app/build.gradle",
    "pc/package.json",
    "pc/package-lock.json",
    "pc/src-tauri/Cargo.toml",
    "pc/src-tauri/Cargo.lock",
    "pc/src-tauri/tauri.conf.json",
    "pc/usb-accessory/Cargo.toml",
    "pc/usb-accessory/Cargo.lock",
    "pc/ud-link/Cargo.toml",
    "pc/ud-link/Cargo.lock",
  ],
};

// `docs` should react to Markdown anywhere under pc/, not to every source file there.
const docsOnlyMarkdownUnder = ["pc/", "magisk/"];

function matches(area, file) {
  return areas[area].some((prefix) => {
    if (area === "docs" && docsOnlyMarkdownUnder.includes(prefix)) {
      return file.startsWith(prefix) && file.toLowerCase().endsWith(".md");
    }
    return prefix.endsWith("/") ? file.startsWith(prefix) : file === prefix;
  });
}

export function classify(files) {
  const result = {};
  for (const area of Object.keys(areas)) {
    result[area] = files.some((file) => matches(area, file));
  }
  if (result.ci) {
    for (const area of Object.keys(areas)) {
      result[area] = true;
    }
  }
  return result;
}

function everything() {
  return Object.fromEntries(Object.keys(areas).map((area) => [area, true]));
}

function changedFiles(base, head) {
  // Three dots: what the head added since it left the base, which is what a pull request shows.
  const out = execFileSync("git", ["diff", "--name-only", "--no-renames", `${base}...${head}`], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  return out.split("\n").filter(Boolean);
}

function main() {
  const args = process.argv.slice(2);
  let result;
  let note = "";

  if (args.includes("--all")) {
    result = everything();
    note = "all areas requested";
  } else if (args.includes("--stdin")) {
    result = classify(readFileSync(0, "utf8").split("\n").map((line) => line.trim()).filter(Boolean));
  } else {
    const [base, head = "HEAD"] = args;
    // A new branch pushes with an all-zero "before" commit; there is nothing to compare to.
    if (!base || /^0+$/.test(base)) {
      result = everything();
      note = "no base commit, so every area counts as changed";
    } else {
      try {
        const files = changedFiles(base, head);
        result = classify(files);
        note = `${files.length} changed file(s) between ${base} and ${head}`;
      } catch (error) {
        result = everything();
        note = `could not compare ${base} with ${head} (${String(error.message).split("\n")[0]}), so every area counts as changed`;
      }
    }
  }

  if (note) {
    console.error(note);
  }
  const lines = Object.entries(result).map(([area, changed]) => `${area}=${changed}`);
  console.log(lines.join("\n"));
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `${lines.join("\n")}\n`);
  }
}

main();
