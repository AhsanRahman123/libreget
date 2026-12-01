#!/usr/bin/env node

import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";
import { execSync } from "child_process";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/**
 * Compute Tauri's monotonic Android versionCode from semver.
 * @param {string} version
 * @returns {number}
 */
export function computeAndroidVersionCode(version) {
  const match = version.match(/^(\d+)\.(\d+)\.(\d+)(?:-([\w.]+))?$/);
  if (!match) {
    throw new Error(`Invalid semver for Android versionCode: ${version}`);
  }
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  return major * 1_000_000 + minor * 1_000 + patch;
}

/**
 * Update `[package].version` inside a Cargo.toml string.
 * @param {string} content
 * @param {string} version
 * @returns {string}
 */
export function updateCargoTomlPackageVersion(content, version) {
  const eol = content.includes("\r\n") ? "\r\n" : "\n";
  const lines = content.split(/\r?\n/);
  let inPackage = false;
  let replaced = false;
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const sectionMatch = line.match(/^\[([^\]]+)\]\s*$/);
    if (sectionMatch) {
      inPackage = sectionMatch[1].trim() === "package";
      continue;
    }
    if (inPackage && /^version\s*=\s*"[^"]+"/.test(line)) {
      lines[i] = line.replace(/^version\s*=\s*"[^"]+"/, `version = "${version}"`);
      replaced = true;
      break;
    }
  }
  if (!replaced) {
    throw new Error("Failed to update [package].version in Cargo.toml");
  }
  return lines.join(eol);
}

/**
 * Update the matching package version inside a Cargo.lock string.
 * @param {string} content
 * @param {string} packageName
 * @param {string} version
 * @returns {string}
 */
export function updateCargoLockPackageVersion(content, packageName, version) {
  const escaped = packageName.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(`(name = "${escaped}"\\r?\\nversion = ")([^"]+)(")`);
  return content.replace(
    re,
    /** @param {string} _ @param {string} a @param {string} _b @param {string} c */
    (_, a, _b, c) => `${a}${version}${c}`,
  );
}

/**
 * Update `tauri.android.versionName` and `tauri.android.versionCode` in tauri.properties.
 * @param {string} content
 * @param {string} version
 * @returns {string}
 */
export function updateAndroidPropertiesText(content, version) {
  const code = computeAndroidVersionCode(version);
  return content
    .replace(/^tauri\.android\.versionName=.*$/m, `tauri.android.versionName=${version}`)
    .replace(/^tauri\.android\.versionCode=.*$/m, `tauri.android.versionCode=${code}`);
}

/** @returns {string} */
function readCurrentVersion() {
  const pkg = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8"));
  return pkg.version;
}

/**
 * @param {string} current
 * @param {string} kind
 * @returns {string}
 */
function bump(current, kind) {
  const match = current.match(/^(\d+)\.(\d+)\.(\d+)(?:-([\w.]+))?$/);
  if (!match) {
    console.error(`Cannot parse current version: ${current}`);
    process.exit(1);
  }
  let maj = Number(match[1]);
  let min = Number(match[2]);
  let patch = Number(match[3]);
  if (kind === "major") {
    maj += 1;
    min = 0;
    patch = 0;
  } else if (kind === "minor") {
    min += 1;
    patch = 0;
  } else if (kind === "patch") {
    patch += 1;
  } else {
    console.error(`Unknown bump kind: ${kind}`);
    process.exit(1);
  }
  return `${maj}.${min}.${patch}`;
}

/**
 * @param {string} name
 * @returns {boolean}
 */
function hasBinary(name) {
  const probe = process.platform === "win32" ? "where" : "which";
  try {
    execSync(`${probe} ${name}`, { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

function runCli() {
  const arg = process.argv[2];
  if (!arg) {
    console.error("Usage: node scripts/bump-version.js <major|minor|patch|X.Y.Z[-suffix]>");
    process.exit(1);
  }

  const current = readCurrentVersion();
  let version;
  if (["major", "minor", "patch"].includes(arg)) {
    version = bump(current, arg);
  } else if (/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(arg)) {
    version = arg;
  } else {
    console.error(`Invalid version: ${arg}`);
    console.error("Expected: major | minor | patch | X.Y.Z[-suffix]");
    process.exit(1);
  }

  console.log(`Bumping ${current} → ${version}`);

  /** @type {string[]} */
  const changed = [];

  /**
   * @param {string} filePath
   * @param {(data: any) => void} mutator
   */
  function writeJson(filePath, mutator) {
    const raw = fs.readFileSync(filePath, "utf8");
    const data = JSON.parse(raw);
    mutator(data);
    const out = JSON.stringify(data, null, 2) + (raw.endsWith("\n") ? "\n" : "");
    if (out !== raw) {
      fs.writeFileSync(filePath, out);
      changed.push(path.relative(root, filePath));
    }
  }

  /**
   * @param {string} filePath
   * @param {(content: string) => string} mutator
   */
  function writeText(filePath, mutator) {
    const original = fs.readFileSync(filePath, "utf8");
    const updated = mutator(original);
    if (updated !== original) {
      fs.writeFileSync(filePath, updated);
      changed.push(path.relative(root, filePath));
    }
  }

  writeJson(path.join(root, "package.json"), (p) => {
    p.version = version;
  });

  const pkgLockPath = path.join(root, "package-lock.json");
  if (fs.existsSync(pkgLockPath)) {
    writeJson(pkgLockPath, (p) => {
      p.version = version;
      if (p.packages && p.packages[""]) {
        p.packages[""].version = version;
      }
    });
  }

  for (const [cargoSubdir, lockPackage] of [
    ["src-tauri", "libreget"],
    ["android", "libreget-android"],
  ]) {
    const tomlPath = path.join(root, cargoSubdir, "Cargo.toml");
    if (fs.existsSync(tomlPath)) {
      writeText(tomlPath, (content) => updateCargoTomlPackageVersion(content, version));
    }
    const lockPath = path.join(root, cargoSubdir, "Cargo.lock");
    if (fs.existsSync(lockPath)) {
      writeText(lockPath, (content) => updateCargoLockPackageVersion(content, lockPackage, version));
    }
  }

  for (const confRel of [
    path.join("src-tauri", "tauri.conf.json"),
    path.join("android", "tauri.conf.json"),
  ]) {
    const confPath = path.join(root, confRel);
    if (fs.existsSync(confPath)) {
      writeJson(confPath, (conf) => {
        conf.version = version;
      });
    }
  }

  const androidPropsPath = path.join(
    root,
    "android",
    "gen",
    "android",
    "app",
    "tauri.properties",
  );
  if (fs.existsSync(androidPropsPath)) {
    writeText(androidPropsPath, (content) => updateAndroidPropertiesText(content, version));
  }

  const changelogStorePath = path.join(root, "src", "lib", "stores", "changelog-store.svelte.ts");
  if (fs.existsSync(changelogStorePath)) {
    writeText(changelogStorePath, (content) =>
      content.replace(
        /(currentVersion\s*=\s*")[^"]+(";)/g,
        /** @param {string} _ @param {string} a @param {string} c */
        (_, a, c) => `${a}${version}${c}`,
      ),
    );
  }

  const aboutProjectPath = path.join(root, "src", "routes", "about", "project", "+page.svelte");
  if (fs.existsSync(aboutProjectPath)) {
    writeText(aboutProjectPath, (content) =>
      content.replace(
        /(const\s+APP_VERSION\s*=\s*")[^"]+(";)/,
        /** @param {string} _ @param {string} a @param {string} c */
        (_, a, c) => `${a}${version}${c}`,
      ),
    );
  }

  const [maj, min] = version.split(".");
  const minorVer = `${maj}.${min}`;
  const securityFiles = [path.join(root, "SECURITY.md"), path.join(root, ".github", "SECURITY.md")];
  for (const secFile of securityFiles) {
    if (fs.existsSync(secFile)) {
      writeText(secFile, (c) =>
        c
          .replace(/\|\s*\d+\.\d+\.x\s*\|\s*✅\s*\|/g, `| ${minorVer}.x  | ✅        |`)
          .replace(/\|\s*<\s*\d+\.\d+\s*\|\s*❌\s*\|/g, `| < ${minorVer}  | ❌        |`),
      );
    }
  }

  if (changed.length === 0) {
    console.error("No files changed — aborting.");
    process.exit(1);
  }

  console.log("Updated files:");
  for (const file of changed) {
    console.log(`  - ${file}`);
  }

  const metainfoAbs = path.join(root, "flatpak", "com.openselena.libreget.metainfo.xml");
  if (hasBinary("appstreamcli")) {
    try {
      execSync(`appstreamcli validate "${metainfoAbs}"`, { stdio: "inherit" });
      console.log("appstreamcli validate: OK");
    } catch {
      console.error("appstreamcli validate failed — aborting.");
      process.exit(1);
    }
  } else {
    console.warn("appstreamcli not found in PATH — skipping metainfo validation.");
  }

  console.log(`v${version}`);
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  runCli();
}
