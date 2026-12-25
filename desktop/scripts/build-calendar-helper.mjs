#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SRC_DIR = path.join(DESKTOP_DIR, "native", "zeno-calendar");
export const CALENDAR_HELPER_PATH = path.join(DESKTOP_DIR, "native", "bin", "zeno-calendar");

function runChecked(cmd, args) {
  const res = spawnSync(cmd, args, { stdio: "inherit" });
  if (res.status !== 0) throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(" ")}`);
}

const MACOS_MIN_VERSION = "13.0";

export function resolveSwiftTarget(arch = process.arch) {
  const norm = String(arch ?? process.arch).trim().toLowerCase();
  if (norm === "arm64" || norm === "aarch64") return `arm64-apple-macos${MACOS_MIN_VERSION}`;
  if (norm === "x64" || norm === "x86_64" || norm === "amd64") return `x86_64-apple-macos${MACOS_MIN_VERSION}`;
  throw new Error(`Unsupported macOS architecture for zeno-calendar: ${arch}`);
}

export function buildCalendarHelper(opts = {}) {
  if (process.platform !== "darwin") throw new Error("zeno-calendar can only be built on macOS");
  const target = resolveSwiftTarget(opts.arch);
  fs.mkdirSync(path.dirname(CALENDAR_HELPER_PATH), { recursive: true });
  runChecked("xcrun", [
    "swiftc", "-O", "-target", target, path.join(SRC_DIR, "main.swift"), "-o", CALENDAR_HELPER_PATH,
    "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist",
    "-Xlinker", path.join(SRC_DIR, "Info.plist"),
  ]);
  console.log(`Built calendar helper (${target}): ${CALENDAR_HELPER_PATH}`);
  return CALENDAR_HELPER_PATH;
}

export function signCalendarHelper(identity) {
  if (!identity) {
    console.warn("No signing identity; leaving zeno-calendar unsigned (ad-hoc linker signature).");
    return false;
  }
  runChecked("codesign", ["--force", "--sign", identity, "--identifier", "com.jarvis.desktop.calendar", CALENDAR_HELPER_PATH]);
  console.log(`Signed calendar helper with: ${identity}`);
  return true;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const argv = process.argv.slice(2);
  let signId = process.env.CSC_NAME;
  let arch = process.arch;
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--sign" && argv[i + 1]) signId = argv[++i];
    else if (argv[i].startsWith("--sign=")) signId = argv[i].slice("--sign=".length);
    else if (argv[i] === "--arch" && argv[i + 1]) arch = argv[++i];
    else if (argv[i].startsWith("--arch=")) arch = argv[i].slice("--arch=".length);
  }
  buildCalendarHelper({ arch });
  signCalendarHelper(signId?.trim() || null);
}
