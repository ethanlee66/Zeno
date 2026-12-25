#!/usr/bin/env node
// Stamp a SemVer release version and monotonic Android versionCode into mobile/package.json & mobile/app.json.
// Usage: node mobile/scripts/stamp-version.mjs <version>
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DEFAULT_MOBILE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/**
 * Derive a strictly monotonic Android integer versionCode from a SemVer version.
 *   base = (major * 10000 + minor * 100 + patch) * 100
 *   stable (x.y.z):          base + 99
 *   rc (x.y.z-rc.N):         base + min(98, 60 + N)
 *   beta (x.y.z-beta.N):     base + min(59, 30 + N)
 *   alpha (x.y.z-alpha.N):   base + min(29, 10 + N)
 *   other prerelease:        base + min(9, max(1, N))
 * Example: 0.7.1-rc.1 -> 70161, 0.7.1 -> 70199, 1.0.0 -> 1000099.
 */
export function computeAndroidVersionCode(rawVersion) {
  const clean = String(rawVersion ?? "").trim().replace(/^v/i, "");
  const m = clean.match(/^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/);
  if (!m) {
    throw new Error(`Invalid SemVer version for Android versionCode: ${rawVersion}`);
  }
  const major = Number(m[1]);
  const minor = Number(m[2]);
  const patch = Number(m[3]);
  const pre = m[4] ?? "";
  if (major > 2099 || minor > 99 || patch > 99) {
    throw new Error(`Version components out of supported Android versionCode range: ${rawVersion}`);
  }
  const base = (major * 10000 + minor * 100 + patch) * 100;
  let suffix = 99;
  if (pre) {
    const lower = pre.toLowerCase();
    const numMatch = lower.match(/(\d+)/);
    const n = numMatch ? Number(numMatch[1]) : 1;
    if (lower.startsWith("rc")) suffix = Math.min(98, 60 + n);
    else if (lower.startsWith("beta")) suffix = Math.min(59, 30 + n);
    else if (lower.startsWith("alpha")) suffix = Math.min(29, 10 + n);
    else suffix = Math.min(9, Math.max(1, n));
  }
  return base + suffix;
}

function writeIfChanged(filePath, nextContent) {
  const prev = fs.readFileSync(filePath, "utf8");
  if (prev !== nextContent) {
    fs.writeFileSync(filePath, nextContent, "utf8");
  }
}

export function stampMobileVersion(rawVersion, mobileDir = DEFAULT_MOBILE_DIR) {
  const clean = String(rawVersion ?? "").trim().replace(/^v/i, "");
  const versionCode = computeAndroidVersionCode(clean);

  const pkgPath = path.join(mobileDir, "package.json");
  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  pkg.version = clean;
  writeIfChanged(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`);

  const appPath = path.join(mobileDir, "app.json");
  const app = JSON.parse(fs.readFileSync(appPath, "utf8"));
  if (!app.expo || !app.expo.android) {
    throw new Error(`Unexpected mobile/app.json layout in ${appPath}`);
  }
  app.expo.version = clean;
  app.expo.android.versionCode = versionCode;
  writeIfChanged(appPath, `${JSON.stringify(app, null, 2)}\n`);

  return { version: clean, versionCode };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  let raw = "";
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--version" && args[i + 1]) raw = args[++i];
    else if (args[i].startsWith("--version=")) raw = args[i].slice("--version=".length);
    else if (!raw && !args[i].startsWith("-")) raw = args[i];
  }
  if (!raw) {
    console.error("usage: node mobile/scripts/stamp-version.mjs <version>");
    process.exit(2);
  }
  const { version, versionCode } = stampMobileVersion(raw);
  console.log(`Stamped mobile version=${version} versionCode=${versionCode}`);
}
