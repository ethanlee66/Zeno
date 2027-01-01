#!/usr/bin/env node
// Stage backend release binaries, macOS helpers (if built), and web/dist into desktop/.staged-resources
// for electron-builder extraResources, so packaged apps run standalone without a source checkout.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const CODE_DIR = path.resolve(DESKTOP_DIR, "..");

export const STAGE_DIR = path.join(DESKTOP_DIR, ".staged-resources");
export const RELEASE_BINARIES = [
  "zeno-server",
  "zeno-event-router",
  "zeno-sync",
  "zeno-mcp",
  "zeno-runtime",
  "zeno-status",
  "zeno-domains",
];

function parseArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--backend-dir" && argv[i + 1]) opts.backendDir = argv[++i];
    else if (argv[i] === "--web-dist" && argv[i + 1]) opts.webDist = argv[++i];
    else if (argv[i] === "--stage-dir" && argv[i + 1]) opts.stageDir = argv[++i];
    else if (argv[i] === "--calendar-bin" && argv[i + 1]) opts.calendarBin = argv[++i];
    else if (argv[i] === "--speech-bin" && argv[i + 1]) opts.speechBin = argv[++i];
  }
  return opts;
}

export function stageResources(opts = {}) {
  const platform = opts.platform ?? process.platform;
  const suffix = platform === "win32" ? ".exe" : "";
  const backendDir = path.resolve(opts.backendDir ?? path.join(CODE_DIR, "backend", "target", "release"));
  const webDist = path.resolve(opts.webDist ?? path.join(CODE_DIR, "web", "dist"));
  const stageDir = path.resolve(opts.stageDir ?? STAGE_DIR);
  const calendarBin = path.resolve(opts.calendarBin ?? path.join(DESKTOP_DIR, "native", "bin", "zeno-calendar"));
  const speechBin = path.resolve(opts.speechBin ?? path.join(DESKTOP_DIR, "native", "bin", "zeno-speech"));

  if (!fs.existsSync(path.join(webDist, "index.html"))) {
    throw new Error(`Missing web console build at ${webDist} (run: pnpm --dir web build)`);
  }
  for (const name of RELEASE_BINARIES) {
    const src = path.join(backendDir, name + suffix);
    if (!fs.existsSync(src)) {
      throw new Error(`Missing release binary ${src} (run: pnpm --dir desktop build:backend)`);
    }
  }

  fs.rmSync(stageDir, { recursive: true, force: true });
  const workerPath = opts.workerPath ?? path.join(CODE_DIR, "pi-worker", "dist", "zeno-pi-worker.mjs");
  if (!fs.existsSync(workerPath)) throw new Error("Missing Pi worker (run: pnpm --dir desktop build:pi)");
  const outBin = path.join(stageDir, "bin");
  const outWeb = path.join(stageDir, "web", "dist");
  fs.mkdirSync(outBin, { recursive: true });
  fs.copyFileSync(workerPath, path.join(outBin, "zeno-pi-worker.mjs"));
  const workerChunks = path.join(path.dirname(workerPath), "chunks");
  if (fs.existsSync(workerChunks)) {
    fs.cpSync(workerChunks, path.join(outBin, "chunks"), { recursive: true });
  }
  fs.mkdirSync(path.dirname(outWeb), { recursive: true });

  const stagedBins = [];
  for (const name of RELEASE_BINARIES) {
    const file = name + suffix;
    const dst = path.join(outBin, file);
    fs.copyFileSync(path.join(backendDir, file), dst);
    if (platform !== "win32") fs.chmodSync(dst, 0o755);
    stagedBins.push(file);
  }
  if (platform === "darwin" && fs.existsSync(calendarBin)) {
    const dst = path.join(outBin, "zeno-calendar");
    fs.copyFileSync(calendarBin, dst);
    fs.chmodSync(dst, 0o755);
    stagedBins.push("zeno-calendar");
  }
  if (platform === "darwin" && fs.existsSync(speechBin)) {
    const dst = path.join(outBin, "zeno-speech");
    fs.copyFileSync(speechBin, dst);
    fs.chmodSync(dst, 0o755);
    stagedBins.push("zeno-speech");
  }

  fs.cpSync(webDist, outWeb, { recursive: true });
  console.log(`Staged ${stagedBins.length} binaries (${stagedBins.join(", ")}) + web/dist into ${stageDir}`);
  return { stageDir, outBin, outWeb, stagedBins };
}

const isMain = (argv1, metaUrl) => {
  if (!argv1) return false;
  const [a, b] = [path.resolve(argv1), fileURLToPath(metaUrl)];
  return process.platform === "win32" ? a.toLowerCase() === b.toLowerCase() : a === b;
};

if (isMain(process.argv[1], import.meta.url)) {
  stageResources(parseArgs(process.argv.slice(2)));
}
