#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { resolveSwiftTarget } from "./build-calendar-helper.mjs";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SOURCE = path.join(DESKTOP_DIR, "native", "zeno-speech", "main.swift");
export const SPEECH_HELPER_PATH = path.join(DESKTOP_DIR, "native", "bin", "zeno-speech");

/** Returns the helper's path, or null when it cannot be built here (it needs the macOS 26 SDK, Xcode 26). */
export function buildSpeechHelper(opts = {}) {
  if (process.platform !== "darwin") throw new Error("zeno-speech can only be built on macOS");
  // A helper of an earlier build, maybe for another architecture, must not be packaged in place of one that failed.
  fs.rmSync(SPEECH_HELPER_PATH, { force: true });
  const target = resolveSwiftTarget(opts.arch);
  fs.mkdirSync(path.dirname(SPEECH_HELPER_PATH), { recursive: true });
  const res = spawnSync("xcrun", [
    "swiftc", "-O", "-swift-version", "5", "-parse-as-library", "-target", target, SOURCE, "-o", SPEECH_HELPER_PATH,
  ], { stdio: "inherit" });
  if (res.status !== 0) {
    fs.rmSync(SPEECH_HELPER_PATH, { force: true });
    console.warn("WARNING: zeno-speech was not built (it needs Xcode 26); on-device transcription will be unavailable.");
    return null;
  }
  console.log(`Built speech helper (${target}): ${SPEECH_HELPER_PATH}`);
  return SPEECH_HELPER_PATH;
}

export function signSpeechHelper(identity) {
  if (!identity) {
    console.warn("No signing identity; leaving zeno-speech unsigned (ad-hoc linker signature).");
    return false;
  }
  const args = ["--force", "--sign", identity, "--identifier", "com.jarvis.desktop.speech", SPEECH_HELPER_PATH];
  const res = spawnSync("codesign", args, { stdio: "inherit" });
  if (res.status !== 0) throw new Error(`Command failed (${res.status}): codesign ${args.join(" ")}`);
  console.log(`Signed speech helper with: ${identity}`);
  return true;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const argv = process.argv.slice(2);
  const option = (name) => (argv.includes(name) ? argv[argv.indexOf(name) + 1] : undefined);
  if (buildSpeechHelper({ arch: option("--arch") })) signSpeechHelper((option("--sign") ?? process.env.CSC_NAME)?.trim() || null);
}
