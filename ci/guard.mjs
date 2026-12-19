#!/usr/bin/env node
// Guards against committing secrets, signing material and oversized files.
//
//   node ci/guard.mjs                 check every tracked file
//   node ci/guard.mjs <base> [<head>] check only files added or changed between two commits
//
// Three checks:
//   1. file names that are signing material or local secrets (keystores, certificates with
//      private keys, provisioning profiles, .env files);
//   2. file contents that look like a credential (private key blocks, well-known token
//      formats, an assigned password or keystore secret);
//   3. files larger than the size limit.
//
// A finding that is intended goes into ci/guard-allow.txt (one `rule path-prefix` per line).
// This is a net for accidents, not an audit: it does not read history and a determined
// obfuscation passes. Uses only Node built-ins.

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "..");

const MAX_BYTES = 5 * 1024 * 1024; // larger files belong in a release, not in the tree
const MAX_SCAN_BYTES = 2 * 1024 * 1024; // contents above this are not scanned for patterns

const forbiddenNames = [
  { rule: "keystore", pattern: /\.(jks|keystore|p12|pfx)$/i },
  { rule: "private-key-file", pattern: /(^|\/)(id_(rsa|dsa|ecdsa|ed25519)|.*\.p8|.*\.key)$/i },
  { rule: "provisioning-profile", pattern: /\.(mobileprovision|provisionprofile)$/i },
  { rule: "env-file", pattern: /(^|\/)\.env(\.(?!example$|sample$|template$)[^/]*)?$/i },
  { rule: "signing-properties", pattern: /(^|\/)(keystore|signing|key)\.properties$/i },
  { rule: "service-credentials", pattern: /(^|\/)(google-services\.json|AuthKey_[A-Z0-9]+\.p8)$/ },
];

const contentPatterns = [
  { rule: "private-key-block", pattern: /-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----/ },
  { rule: "github-token", pattern: /\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b/ },
  { rule: "aws-access-key", pattern: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/ },
  { rule: "google-api-key", pattern: /\bAIza[0-9A-Za-z_-]{35}\b/ },
  { rule: "slack-token", pattern: /\bxox[abprs]-[0-9A-Za-z-]{20,}\b/ },
  { rule: "npm-token", pattern: /\bnpm_[A-Za-z0-9]{36}\b/ },
  // Tauri updater private keys and minisign secret keys are base64 that starts this way.
  { rule: "minisign-secret-key", pattern: /\b(?:dW50cnVzdGVkIGNvbW1lbnQ6IHJzaWduIGVuY3J5cHRlZCBzZWNyZXQga2V5|RWRTY0w)[A-Za-z0-9+/=]{40,}/ },
  // storePassword "x", keyPassword = 'x', and the like, with a literal value.
  {
    rule: "assigned-signing-secret",
    pattern: /\b(?:storePassword|keyPassword|keystorePassword|signingPassword)\b\s*[=:]?\s*["'][^"'$\s]{4,}["']/,
  },
];

function git(args) {
  return execFileSync("git", args, { cwd: repo, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
}

function filesToCheck(base, head) {
  if (base && !/^0+$/.test(base)) {
    try {
      // Added, copied, modified or renamed; deleted files have nothing to check.
      return git(["diff", "--name-only", "--diff-filter=ACMR", "-z", `${base}...${head}`])
        .split("\0")
        .filter(Boolean);
    } catch {
      console.error(`Could not compare ${base} with ${head}; checking every tracked file instead.`);
    }
  }
  return git(["ls-files", "-z"]).split("\0").filter(Boolean);
}

function loadAllowList() {
  const path = join(here, "guard-allow.txt");
  if (!existsSync(path)) {
    return [];
  }
  return readFileSync(path, "utf8")
    .split("\n")
    .map((line) => line.replace(/#.*$/, "").trim())
    .filter(Boolean)
    .map((line) => {
      const [rule, ...rest] = line.split(/\s+/);
      return { rule, prefix: rest.join(" ") };
    });
}

const allowList = loadAllowList();
const allowed = (rule, file) =>
  allowList.some((entry) => (entry.rule === rule || entry.rule === "*") && file.startsWith(entry.prefix));

const [base, head = "HEAD"] = process.argv.slice(2);
const files = filesToCheck(base, head);
const findings = [];
let scanned = 0;

for (const file of files) {
  const path = join(repo, file);
  let stat;
  try {
    stat = statSync(path);
  } catch {
    continue; // deleted in the working tree, or a submodule entry
  }
  if (!stat.isFile()) {
    continue;
  }

  for (const { rule, pattern } of forbiddenNames) {
    if (pattern.test(file) && !allowed(rule, file)) {
      findings.push(`${file}: file name looks like signing material or a local secret [${rule}]`);
    }
  }

  if (stat.size > MAX_BYTES && !allowed("large-file", file)) {
    findings.push(
      `${file}: ${(stat.size / 1024 / 1024).toFixed(1)} MB is over the ${MAX_BYTES / 1024 / 1024} MB limit [large-file]`
    );
  }

  if (stat.size === 0 || stat.size > MAX_SCAN_BYTES) {
    continue;
  }
  const buffer = readFileSync(path);
  if (buffer.subarray(0, 8000).includes(0)) {
    continue; // binary
  }
  scanned += 1;
  const lines = buffer.toString("utf8").split("\n");
  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    if (line.length > 20000) {
      continue; // minified bundles and embedded data
    }
    for (const { rule, pattern } of contentPatterns) {
      if (pattern.test(line) && !allowed(rule, file)) {
        findings.push(`${file}:${index + 1}: looks like a credential [${rule}]`);
      }
    }
  }
}

if (findings.length > 0) {
  console.error(`Guard found ${findings.length} problem(s):`);
  for (const finding of findings) {
    console.error(`  - ${finding}`);
  }
  console.error(
    "\nRemove the file or value (and rotate the secret if it was real). If the finding is\n" +
      "intended, add `<rule> <path prefix>` to ci/guard-allow.txt with a comment saying why."
  );
  process.exit(1);
}

console.log(`Guard passed: ${files.length} file(s) checked, ${scanned} scanned for credentials.`);
