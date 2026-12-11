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

export function buildCalendarHelper() {
  if (process.platform !== "darwin") throw new Error("zeno-calendar can only be built on macOS");
  fs.mkdirSync(path.dirname(CALENDAR_HELPER_PATH), { recursive: true });
  runChecked("xcrun", [
    "swiftc", "-O", path.join(SRC_DIR, "main.swift"), "-o", CALENDAR_HELPER_PATH,
    "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__info_plist",
    "-Xlinker", path.join(SRC_DIR, "Info.plist"),
  ]);
  console.log(`Built calendar helper: ${CALENDAR_HELPER_PATH}`);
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
  const i = process.argv.indexOf("--sign");
  buildCalendarHelper();
  signCalendarHelper((i >= 0 ? process.argv[i + 1] : process.env.CSC_NAME)?.trim() || null);
}
