#!/usr/bin/env node
// Count CJK string/JSX literals in web/src outside src/i18n.
// Usage: node scripts/check-i18n.mjs [--max N] [--verbose]
// Non-failing by default; with --max N exits 1 when the total exceeds N.
// Lines containing `i18n-ignore` (e.g. a trailing comment) are skipped.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(root, "src");
const args = process.argv.slice(2);
const maxIdx = args.indexOf("--max");
const max = maxIdx >= 0 ? Number(args[maxIdx + 1]) : null;
const verbose = args.includes("--verbose");

const CJK = /[　-〿㐀-䶿一-鿿＀-￯]/;

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      if (p === join(src, "i18n")) continue;
      walk(p, out);
    } else if (/\.(tsx?|mts)$/.test(name) && !name.endsWith(".d.ts")) {
      out.push(p);
    }
  }
  return out;
}

// Strip comments, then collect quoted literals, template chunks and JSX text containing CJK.
function literals(code) {
  const found = [];
  let i = 0;
  const n = code.length;
  let jsxText = "";
  const flushText = () => {
    if (CJK.test(jsxText)) found.push(jsxText.trim());
    jsxText = "";
  };
  while (i < n) {
    const c = code[i];
    const next = code[i + 1];
    if (c === "/" && next === "/") {
      flushText();
      while (i < n && code[i] !== "\n") i++;
      continue;
    }
    if (c === "/" && next === "*") {
      flushText();
      const end = code.indexOf("*/", i + 2);
      i = end < 0 ? n : end + 2;
      continue;
    }
    if (c === '"' || c === "'" || c === "`") {
      flushText();
      let j = i + 1;
      let buf = "";
      while (j < n && code[j] !== c) {
        if (code[j] === "\\") { buf += code[j] + code[j + 1]; j += 2; continue; }
        if (c !== "`" && code[j] === "\n") break;
        buf += code[j++];
      }
      if (CJK.test(buf)) found.push(buf);
      i = j + 1;
      continue;
    }
    if (c === ">" || c === "}" ) { flushText(); i++; continue; }
    if (c === "<" || c === "{" || c === "\n") { flushText(); i++; continue; }
    jsxText += c;
    i++;
  }
  flushText();
  return found;
}

const rows = [];
for (const file of walk(src)) {
  const code = readFileSync(file, "utf8").split("\n").filter((l) => !l.includes("i18n-ignore")).join("\n");
  const lits = literals(code);
  if (lits.length) rows.push([relative(root, file), lits]);
}
rows.sort((a, b) => b[1].length - a[1].length);
let total = 0;
for (const [file, lits] of rows) {
  total += lits.length;
  console.log(`${String(lits.length).padStart(5)}  ${file}`);
  if (verbose) for (const l of lits) console.log(`         ${l.slice(0, 80)}`);
}
console.log(`${String(total).padStart(5)}  TOTAL (${rows.length} files)`);
if (max !== null && Number.isFinite(max) && total > max) {
  console.error(`check-i18n: ${total} CJK literals exceed --max ${max}`);
  process.exit(1);
}
