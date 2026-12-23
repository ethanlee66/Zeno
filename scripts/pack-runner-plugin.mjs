#!/usr/bin/env node
// Pack a folder with a `zeno-runner-v1` program into a plugin package for Settings → Task sessions.
// Usage: node scripts/pack-runner-plugin.mjs <folder> --id my-agent --label "My agent" --version 1.0.0 --command run.sh
//          [--os macos|windows|linux] [--arch aarch64|x86_64] [--out <dir>]
// os and arch default to this computer. Format: docs/design/collector-plugins.md §6. Needs the `zip` command.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";

const MB = 1024 * 1024;
const [MAX_ZIP, MAX_UNPACKED, MAX_DESCRIPTOR, MAX_FILES] = [64 * MB, 256 * MB, 64 * 1024, 64];
const PATH_RX = /^[A-Za-z0-9_-][A-Za-z0-9._-]*(?:\/[A-Za-z0-9_-][A-Za-z0-9._-]*)*$/;
const fail = (message) => { console.error(`pack-runner-plugin: ${message}`); process.exit(1); };
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** Every file below `dir` as a `/` path; dotfiles and `__MACOSX` are left out. */
function listFiles(dir, prefix = "") {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const rel = prefix + e.name;
    if (e.name.startsWith(".") || e.name === "__MACOSX") return [];
    if (e.isDirectory()) return listFiles(path.join(dir, e.name), `${rel}/`);
    if (!e.isFile()) fail(`${rel} is not a regular file (links are not supported)`);
    return [rel];
  });
}

let args;
try {
  const text = { type: "string" };
  args = parseArgs({ allowPositionals: true, options: { id: text, label: text, version: text, command: text, os: text, arch: text, out: text } });
} catch (e) { fail(e.message); }
const { values: opt, positionals } = args;
if (positionals.length !== 1) fail("give exactly one folder to pack");
for (const key of ["id", "label", "version", "command"]) if (!opt[key]?.trim()) fail(`--${key} is required`);

const source = path.resolve(positionals[0]);
if (!fs.statSync(source, { throwIfNoEntry: false })?.isDirectory()) fail(`not a folder: ${source}`);
const system = opt.os ?? { darwin: "macos", win32: "windows", linux: "linux" }[process.platform];
const arch = opt.arch ?? { arm64: "aarch64", x64: "x86_64" }[process.arch];
if (!["macos", "windows", "linux"].includes(system)) fail("--os must be macos, windows or linux");
if (!["aarch64", "x86_64"].includes(arch)) fail("--arch must be aarch64 or x86_64");
if (!/^[a-z0-9][a-z0-9-]{0,47}$/.test(opt.id)) fail("--id: lowercase letters, digits and -, 48 characters at most");
for (const [key, max] of [["label", 80], ["version", 40]]) {
  if ([...opt[key]].length > max || /\p{Cc}/u.test(opt[key])) fail(`--${key}: one line of at most ${max} characters`);
}

const out = path.resolve(opt.out ?? ".");
const inside = path.relative(source, out);
if (!inside.startsWith("..") && !path.isAbsolute(inside)) fail("--out must be outside the packed folder");
const command = opt.command.replace(/^\.\//, "");
const names = listFiles(source).filter((name) => name !== "plugin.json").sort();
if (!names.includes(command)) fail(`--command ${command} is not a file in ${source}`);
if (names.length > MAX_FILES) fail(`${names.length} files; the limit is ${MAX_FILES}`);
const seen = new Set(["plugin.json"]);
for (const name of names) {
  if (name.length > 200 || !PATH_RX.test(name)) fail(`file name not allowed: ${name} (letters, digits, ".", "_", "-"; 200 characters at most)`);
  if (seen.has(name.toLowerCase())) fail(`two files have the same name except for case: ${name}`);
  seen.add(name.toLowerCase());
}
if (names.reduce((sum, name) => sum + fs.statSync(path.join(source, name)).size, MAX_DESCRIPTOR) > MAX_UNPACKED) fail("the files are larger than 256 MB");

const stage = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-pack-"));
process.on("exit", () => fs.rmSync(stage, { recursive: true, force: true }));
const files = names.map((name) => {
  const [from, to] = [path.join(source, name), path.join(stage, name)];
  fs.mkdirSync(path.dirname(to), { recursive: true });
  fs.copyFileSync(from, to);
  const executable = name === command || (process.platform !== "win32" && (fs.statSync(from).mode & 0o111) !== 0);
  return { path: name, sha256: sha256(fs.readFileSync(to)), ...(executable && { executable }) };
});
const descriptor = JSON.stringify({ protocol: "zeno-runner-v1", id: opt.id, label: opt.label.trim(), version: opt.version.trim(), os: system, arch, command, files }, null, 2);
if (Buffer.byteLength(descriptor) > MAX_DESCRIPTOR) fail("plugin.json would be larger than 64 KB");
fs.writeFileSync(path.join(stage, "plugin.json"), descriptor);

fs.mkdirSync(out, { recursive: true });
const target = path.join(out, `${opt.id}-${opt.version.trim().replace(/[^A-Za-z0-9._-]+/g, "-")}-${system}-${arch}.zip`);
fs.rmSync(target, { force: true }); // `zip` would add to an existing archive.
const zip = spawnSync("zip", ["-q", "-X", "-r", target, "."], { cwd: stage, encoding: "utf8" });
if (zip.error) fail(`cannot run the zip command: ${zip.error.message}`);
if (zip.status !== 0) fail(`zip failed: ${(zip.stderr || zip.stdout).trim()}`);
if (fs.statSync(target).size > MAX_ZIP) { fs.rmSync(target); fail("the package is larger than 64 MB"); }
console.log(`${target}\nSHA-256 ${sha256(fs.readFileSync(target))}`);
