#!/usr/bin/env node
// Enforce Zeno cross-repo guardrails (prompts, backend, structured toast, desktop)
// with strict-zero rules and ratchet ceilings. Zero external dependencies; POSIX & Windows safe.
// Usage: node scripts/check-guardrails.mjs [--verbose]
// Exits 1 if any strict-zero rule has violations or any ratchet ceiling is exceeded.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const verbose = process.argv.includes("--verbose");

const BACKEND_MAX_LINES = 1200;

// Ratchet ceilings for legacy large non-test Rust files (> 1200 lines).
// Counts may only decrease, never increase. Lower the ceiling in the same PR when shrinking a file.
const BACKEND_FILE_LINE_RATCHET = {};

// The folders of backend/src, lowest first: code in a folder may use its own folder and the ones before it. Every module
// is in one of them (`crate::<folder>::<module>`); what a folder holds is said in its mod.rs.
const BACKEND_FOLDERS = [
  "base", "data", "knowledge", "channels", "engines", "work", "learning", "setup", "migrations", "ask", "intake", "tools", "server",
];

// The project's former name may appear only at explicit compatibility sites (docs/MIGRATING.md): in whole files that
// exist to accept or migrate it …
const LEGACY_NAME = "jar" + "vis";
const LEGACY_NAME_ALLOW_FILES = new Set([
  "backend/src/base/legacy.rs", "backend/tests/legacy_compat.rs", "desktop/src/main/legacy.ts",
  "desktop/src/tests/legacy.test.ts",
  "desktop/src/tests/dataroot.test.ts", // legacy root env var / desktop-config key fallbacks
  "web/src/legacy.ts",
  "desktop/scripts/build-backend.mjs", // opt-in legacy binary symlinks
  "desktop/scripts/install-macos.mjs", // removes the pre-rename app bundle and migrates its userData config
  "docs/MIGRATING.md",
]);
// … and as single tokens anywhere: the Electron appId / bundle id (changing it orphans macOS TCC grants and userData),
// the persisted desktop-config key, and shell `${LEGACY_ENV:-...}` fallbacks in the launchd scripts.
const LEGACY_NAME_ALLOW_TOKENS_RE = new RegExp(
  `com\\.${LEGACY_NAME}\\.desktop|${LEGACY_NAME}Root|\\$\\{${LEGACY_NAME.toUpperCase()}_[A-Z_]+:-`, "g"
);

// Built dynamically so the legacy-name rule does not flag this guardrail script itself.
const LEGACY_PREFIX_RE = new RegExp("\\b(?:" + "JAR" + "VIS|" + "jar" + "vis)_[A-Za-z0-9_]*", "g");
const TEST_REAL_PATH_RULES = [
  { label: "~/ZenoData", re: /(?:~|\$HOME|\$\{HOME\})\/ZenoData\b/g },
  { label: "macOS user path", re: new RegExp("(?<![A-Za-z0-9._/-])/Us" + "ers/[A-Za-z0-9._-]+", "g") },
  {
    label: "Linux user path",
    re: new RegExp("(?<![A-Za-z0-9._/-])/ho" + "me/(?!(?:you|your-?name|username|user|me)(?:/|$|[\"'`\\s]))[A-Za-z0-9._-]+", "g"),
  },
  {
    label: "Windows user path",
    re: new RegExp("C:\\\\Us" + "ers\\\\(?!(?:you|your-?name|username|user|me)(?:\\\\|$|[\"'`\\s]))[A-Za-z0-9._-]+", "gi"),
  },
];

// Conversations live in state/zeno.db: code that still looks for their old files finds none and reports "no data"
// instead of failing. `state/runner_sessions/<id>/turns/` stays a directory.
const OLD_SESSION_FILE_RE = /state\/chat_sessions|state\/chat(?:\/main|")|\brunner_sessions\/[^"]*\.jsonl?\b|"messages\.jsonl"|"events\.jsonl"|"meta\.json"/;
// The DingTalk collector's own event log.
const OLD_SESSION_FILE_ALLOW = new Set(["backend/src/channels/sync/dingtalk.rs"]);

const SENSITIVE_IDENT_RE = /[A-Za-z0-9_$]*(?:token|cookie|password|passwd|secret)[A-Za-z0-9_$]*/i;
const SENSITIVE_TEMPLATE_LABEL_RE = /\b(?:token|cookie|cookies|password|passwd|secret)\s*[:=]\s*$/i;

function toPosix(p) {
  return p.replace(/\\/g, "/");
}

function relPath(absPath) {
  return toPosix(relative(root, absPath));
}

function readNormalized(absPath) {
  return readFileSync(absPath, "utf8").replace(/\r\n/g, "\n");
}

function countLines(normalizedText) {
  if (normalizedText.length === 0) return 0;
  const parts = normalizedText.split("\n");
  return normalizedText.endsWith("\n") ? parts.length - 1 : parts.length;
}

function walk(dir, filterFn, out = []) {
  if (!existsSync(dir)) return out;
  for (const name of readdirSync(dir).sort()) {
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) {
      walk(p, filterFn, out);
    } else if (filterFn(name, p)) {
      out.push(p);
    }
  }
  return out;
}

function lineNumberAt(text, index) {
  let line = 1;
  for (let i = 0; i < index && i < text.length; i++) {
    if (text[i] === "\n") line++;
  }
  return line;
}

// Strip // and /* */ comments in JS/TS while preserving string/template literals and exact line numbers.
function stripJsComments(code) {
  let out = "";
  let i = 0;
  const n = code.length;
  while (i < n) {
    const c = code[i];
    const next = code[i + 1];
    if (c === "/" && next === "/") {
      while (i < n && code[i] !== "\n") { out += " "; i++; }
      continue;
    }
    if (c === "/" && next === "*") {
      out += "  ";
      i += 2;
      while (i < n && !(code[i] === "*" && code[i + 1] === "/")) {
        out += code[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < n) { out += "  "; i += 2; }
      continue;
    }
    if (c === '"' || c === "'" || c === "`") {
      const q = c;
      out += q;
      i++;
      while (i < n && code[i] !== q) {
        if (code[i] === "\\" && i + 1 < n) {
          out += code[i] + code[i + 1];
          i += 2;
          continue;
        }
        if (q !== "`" && code[i] === "\n") break;
        out += code[i++];
      }
      if (i < n && code[i] === q) { out += q; i++; }
      continue;
    }
    out += c;
    i++;
  }
  return out;
}

// Analyze a Rust source file line-by-line:
// - strips // and nested /* */ comments while preserving string/raw-string/char literals and exact line numbers
// - tracks #[cfg(test)] / #[cfg(all(test, ...))] / #[cfg(any(test, ...))] item scopes accurately via balanced braces
function analyzeRustFile(code, wholeFileIsTest) {
  const n = code.length;
  let clean = "";
  const isTestLines = [];
  let lineIdx = 0;

  let braceDepth = 0;
  let pendingCfgTest = false;
  let cfgTestStartDepth = -1;
  let inCfgTestBlock = false;
  let currentLineHasTest = wholeFileIsTest;

  const isIdentChar = (ch) => ch !== undefined && /[A-Za-z0-9_]/.test(ch);

  const pushChar = (ch) => {
    clean += ch;
    if (ch === "\n") {
      isTestLines[lineIdx] = wholeFileIsTest || currentLineHasTest;
      lineIdx++;
      currentLineHasTest = wholeFileIsTest || inCfgTestBlock || pendingCfgTest;
    }
  };

  let i = 0;
  while (i < n) {
    const c = code[i];
    const next = code[i + 1];

    // Line comment
    if (c === "/" && next === "/") {
      while (i < n && code[i] !== "\n") { pushChar(" "); i++; }
      continue;
    }

    // Nested block comment
    if (c === "/" && next === "*") {
      let depth = 1;
      pushChar(" "); pushChar(" ");
      i += 2;
      while (i < n && depth > 0) {
        if (code[i] === "/" && code[i + 1] === "*") {
          depth++;
          pushChar(" "); pushChar(" ");
          i += 2;
        } else if (code[i] === "*" && code[i + 1] === "/") {
          depth--;
          pushChar(" "); pushChar(" ");
          i += 2;
        } else {
          pushChar(code[i] === "\n" ? "\n" : " ");
          i++;
        }
      }
      continue;
    }

    // Raw string literals: r"...", r#"..."#, br#"..."#, cr#"..."#
    if ((c === "r" || ((c === "b" || c === "c") && next === "r")) && !isIdentChar(code[i - 1])) {
      let j = c === "r" ? i + 1 : i + 2;
      let hashes = 0;
      while (j < n && code[j] === "#") { hashes++; j++; }
      if (j < n && code[j] === '"') {
        while (i <= j) pushChar(code[i++]);
        const endSeq = '"' + "#".repeat(hashes);
        while (i < n) {
          if (code.startsWith(endSeq, i)) {
            for (let k = 0; k < endSeq.length; k++) pushChar(code[i++]);
            break;
          }
          pushChar(code[i++]);
        }
        continue;
      }
    }

    // Normal or byte/c string literal
    if (c === '"') {
      pushChar(code[i++]);
      while (i < n) {
        if (code[i] === "\\" && i + 1 < n) {
          pushChar(code[i++]);
          pushChar(code[i++]);
          continue;
        }
        const ch = code[i++];
        pushChar(ch);
        if (ch === '"') break;
      }
      continue;
    }

    // Char literal (distinguished from lifetimes like 'a / 'static)
    if (c === "'") {
      if (next === "\\") {
        pushChar(code[i++]);
        pushChar(code[i++]);
        while (i < n && code[i] !== "'" && code[i] !== "\n") {
          pushChar(code[i++]);
        }
        if (i < n && code[i] === "'") pushChar(code[i++]);
        continue;
      }
      if (next !== undefined && next !== "\n" && code[i + 2] === "'") {
        pushChar(code[i++]);
        pushChar(code[i++]);
        pushChar(code[i++]);
        continue;
      }
    }

    // Detect #[cfg(...test...)] attribute outside an already-active cfg(test) block
    if (!inCfgTestBlock && c === "#" && next === "[") {
      let j = i + 2;
      let bDepth = 1;
      while (j < n && bDepth > 0) {
        if (code[j] === "[") bDepth++;
        else if (code[j] === "]") bDepth--;
        j++;
      }
      const attrText = code.slice(i, j);
      if (/^#\[\s*cfg\s*\(\s*(?:test|(?:all|any)\s*\([^)]*\btest\b[^)]*\))\s*\)\s*\]$/s.test(attrText)) {
        pendingCfgTest = true;
        currentLineHasTest = true;
      }
      while (i < j) pushChar(code[i++]);
      continue;
    }

    if (c === "{") {
      if (pendingCfgTest) {
        inCfgTestBlock = true;
        cfgTestStartDepth = braceDepth;
        pendingCfgTest = false;
        currentLineHasTest = true;
      }
      braceDepth++;
      pushChar(c);
      i++;
      continue;
    }

    if (c === "}") {
      braceDepth = Math.max(0, braceDepth - 1);
      if (inCfgTestBlock && braceDepth === cfgTestStartDepth) {
        currentLineHasTest = true;
        inCfgTestBlock = false;
        cfgTestStartDepth = -1;
      }
      pushChar(c);
      i++;
      continue;
    }

    if (c === ";" && pendingCfgTest) {
      currentLineHasTest = true;
      pendingCfgTest = false;
      pushChar(c);
      i++;
      continue;
    }

    pushChar(c);
    i++;
  }

  isTestLines[lineIdx] = wholeFileIsTest || currentLineHasTest;

  return {
    rawLines: code.split("\n"),
    cleanLines: clean.split("\n"),
    isTestLines,
  };
}

/**
 * The paths starting at `text[at]` (a name, `*` or a `{...}` of them), each cut after `depth` names, as `{ names, at }`:
 * `{a::b::c, d::{e, f}}` with depth 2 gives a::b, d::e and d::f.
 */
function pathsAt(text, at, depth) {
  at += /^\s*/.exec(text.slice(at, at + 200))[0].length;
  if (text[at] === "{") {
    const paths = [];
    let nested = 0;
    let expectPath = true;
    for (let i = at + 1; i < text.length; i++) {
      const c = text[i];
      if (expectPath && /[A-Za-z_*{]/.test(c)) {
        paths.push(...pathsAt(text, i, depth));
        expectPath = false;
      }
      if (c === "{") nested++;
      else if (c === "}" && nested-- === 0) break;
      else if (c === "," && nested === 0) expectPath = true;
    }
    return paths;
  }
  const [, name, more] = /^(\*|[A-Za-z0-9_]+)(\s*::\s*(?=[A-Za-z_*{]))?/.exec(text.slice(at, at + 200)) ?? [];
  if (!name) return [];
  if (!more || depth === 1) return [{ names: [name], at }];
  return pathsAt(text, at + name.length + more.length, depth - 1).map((p) => ({ names: [name, ...p.names], at: p.at }));
}

/**
 * Modules (`folder::module`) that non-test code of a file uses, through `crate::` or a `super::` that leaves its module;
 * `*` for a use that hides which modules it means: the crate or a folder as a whole, or under another name.
 */
function backendModuleRefs(parsed, modPath) {
  const text = parsed.cleanLines.map((l, i) => (parsed.isTestLines[i] ? "" : l)).join("\n");
  const refs = [];
  const add = (module, at) => refs.push({ module, line: lineNumberAt(text, at) });
  const isWhole = (name) => name === undefined || name === "*" || name === "self";
  for (const m of text.matchAll(/\bcrate\s+(?:as|self)\b|(?<![A-Za-z0-9_:])(?:::)?zeno::/g)) add("*", m.index);
  for (const m of text.matchAll(/(?<![A-Za-z0-9_:])(crate::|(?:super::)+)(?=\s*[A-Za-z_{*])/g)) {
    // `super::` once for each level up to the folder; more often: the crate root, or from an inline module.
    const fromRoot = m[1] === "crate::";
    if (!fromRoot && m[1].length / "super::".length < modPath.length - 1) continue;
    for (const { names: [first, second], at } of pathsAt(text, m.index + m[1].length, 2)) {
      if (BACKEND_FOLDERS.includes(first)) add(isWhole(second) ? "*" : `${first}::${second}`, at);
      else if (isWhole(first)) add("*", at);
      else if (!fromRoot) add(`${modPath[0]}::${first}`, at);
    }
  }
  return refs;
}

/** Shortest way from `start` back to itself in `graph` (Map of module -> Map of used module -> where), [] when none. */
function loopThrough(graph, start) {
  const cameFrom = new Map([[start, null]]);
  for (const module of cameFrom.keys()) {
    for (const next of graph.get(module).keys()) {
      if (next === start) {
        const loop = [];
        for (let m = module; m !== null; m = cameFrom.get(m)) loop.unshift(m);
        return loop;
      }
      if (!cameFrom.has(next)) cameFrom.set(next, module);
    }
  }
  return [];
}

// ---------------------------------------------------------------------------
// 1. Prompt zh-CN / en parity & {placeholder} parity
// ---------------------------------------------------------------------------
function checkPromptsSync() {
  const hits = [];
  const zhDir = join(root, "scripts/prompts/zh-CN");
  const enDir = join(root, "scripts/prompts/en");

  if (!existsSync(zhDir) || !existsSync(enDir)) {
    hits.push({
      file: "scripts/prompts",
      line: 1,
      snippet: "Missing scripts/prompts/zh-CN or scripts/prompts/en directory",
    });
    return hits;
  }

  const zhFiles = readdirSync(zhDir).filter((n) => n.endsWith(".md")).sort();
  const enFiles = readdirSync(enDir).filter((n) => n.endsWith(".md")).sort();
  const zhSet = new Set(zhFiles);
  const enSet = new Set(enFiles);

  if (zhFiles.length === 0) {
    hits.push({ file: "scripts/prompts/zh-CN", line: 1, snippet: "No .md prompt files found" });
  }

  for (const name of zhFiles) {
    if (!enSet.has(name)) {
      hits.push({
        file: `scripts/prompts/zh-CN/${name}`,
        line: 1,
        snippet: `Missing English counterpart scripts/prompts/en/${name}`,
      });
    }
  }
  for (const name of enFiles) {
    if (!zhSet.has(name)) {
      hits.push({
        file: `scripts/prompts/en/${name}`,
        line: 1,
        snippet: `Missing zh-CN counterpart scripts/prompts/zh-CN/${name}`,
      });
    }
  }

  const extractPlaceholders = (text) => {
    const out = new Set();
    for (const m of text.matchAll(/\{([a-z0-9_]+)\}/g)) out.add(m[1]);
    return out;
  };

  for (const name of zhFiles) {
    if (!enSet.has(name)) continue;
    const zhText = readNormalized(join(zhDir, name));
    const enText = readNormalized(join(enDir, name));
    if (!zhText.trim()) {
      hits.push({ file: `scripts/prompts/zh-CN/${name}`, line: 1, snippet: "Empty zh-CN prompt file" });
    }
    if (!enText.trim()) {
      hits.push({ file: `scripts/prompts/en/${name}`, line: 1, snippet: "Empty en prompt file" });
    }
    const zhPh = extractPlaceholders(zhText);
    const enPh = extractPlaceholders(enText);
    const missingInEn = [...zhPh].filter((p) => !enPh.has(p)).sort();
    const extraInEn = [...enPh].filter((p) => !zhPh.has(p)).sort();
    if (missingInEn.length > 0 || extraInEn.length > 0) {
      const parts = [];
      if (missingInEn.length > 0) parts.push(`missing in en: ${missingInEn.map((p) => `{${p}}`).join(", ")}`);
      if (extraInEn.length > 0) parts.push(`extra in en: ${extraInEn.map((p) => `{${p}}`).join(", ")}`);
      hits.push({
        file: `scripts/prompts/en/${name}`,
        line: 1,
        snippet: `Placeholder mismatch (${parts.join("; ")})`,
      });
    }
  }

  return hits;
}

// ---------------------------------------------------------------------------
// 2 & 3 & 4. Backend Rust checks (legacy prefix, line-count ratchet, test data root)
// ---------------------------------------------------------------------------
function checkBackend() {
  const legacyHits = [];
  const testPathHits = [];
  const sessionFileHits = [];
  const lineHits = [];
  const lineRatchetStats = [];
  const folderHits = [];
  const cycleHits = [];
  const hiddenHits = [];
  const testProgramHits = [];
  const crateRefs = [];

  const srcFiles = walk(join(root, "backend/src"), (name) => name.endsWith(".rs"));
  const integTestFiles = walk(join(root, "backend/tests"), (name) => name.endsWith(".rs"));

  for (const file of srcFiles) {
    const rel = relPath(file);
    const raw = readNormalized(file);
    const isPureTestsRs = rel === "backend/src/tests.rs" || rel.endsWith("/tests.rs");
    const isWholeTestFile = isPureTestsRs || rel === "backend/src/base/testkit.rs";
    const isLegacyFile = rel === "backend/src/base/legacy.rs";

    // Rule 3: Backend non-test file line count cap + ratchet
    if (!isPureTestsRs) {
      const lines = countLines(raw);
      const isRatcheted = Object.prototype.hasOwnProperty.call(BACKEND_FILE_LINE_RATCHET, rel);
      const limit = isRatcheted ? BACKEND_FILE_LINE_RATCHET[rel] : BACKEND_MAX_LINES;
      if (isRatcheted) {
        lineRatchetStats.push({ file: rel, lines, limit });
      }
      if (lines > limit) {
        const kind = isRatcheted ? `ratchet ceiling ${limit}` : `max ${BACKEND_MAX_LINES}`;
        lineHits.push({
          file: rel,
          line: lines,
          snippet: `${lines} lines (exceeds ${kind} by ${lines - limit})`,
        });
      }
    }

    const parsed = analyzeRustFile(raw, isWholeTestFile);

    // Rules 6 & 7 input: which module uses which (binaries and lib.rs are above all of them; tests, also the files of a
    // tests/ directory, may use any)
    const modPath = rel.slice("backend/src/".length).replace(/(?:\/mod)?\.rs$/, "").split("/");
    const isTestOnly = isWholeTestFile || rel.endsWith("_tests.rs") || modPath.includes("tests");
    const isModuleList = modPath.length === 1 && (modPath[0] === "lib" || BACKEND_FOLDERS.includes(modPath[0]));
    const isModule = modPath[0] !== "bin" && !isModuleList;
    if (isModule && !(modPath.length > 1 && BACKEND_FOLDERS.includes(modPath[0]))) {
      folderHits.push({ file: rel, line: 1, snippet: "not in one of the folders" });
    } else if (isModule && !isTestOnly) {
      crateRefs.push({ rel, from: `${modPath[0]}::${modPath[1]}`, rawLines: parsed.rawLines, refs: backendModuleRefs(parsed, modPath) });
    }

    // Rule 7 input: names every module can reach under the crate root or a folder although they come from a module.
    if (!isTestOnly) {
      const shared = isModuleList ? /\buse\s+(?!std\b)|(?<![A-Za-z0-9_:])[a-z][a-z0-9_]*::/ : /#\[macro_export\b/;
      parsed.cleanLines.forEach((text, idx) => {
        if (!parsed.isTestLines[idx] && shared.test(text) && !/^\s*use std\b/.test(text)) {
          hiddenHits.push({ file: rel, line: idx + 1, snippet: parsed.rawLines[idx].trim() });
        }
      });
    }

    // Rule 2: Legacy prefix isolation (outside legacy.rs & test code)
    if (!isLegacyFile && !isWholeTestFile) {
      for (let idx = 0; idx < parsed.rawLines.length; idx++) {
        if (parsed.isTestLines[idx]) continue;
        LEGACY_PREFIX_RE.lastIndex = 0;
        let m;
        while ((m = LEGACY_PREFIX_RE.exec(parsed.rawLines[idx])) !== null) {
          legacyHits.push({
            file: rel,
            line: idx + 1,
            snippet: parsed.rawLines[idx].trim(),
          });
        }
      }
    }

    // Rule 5: old conversation files outside session_store/ (comments and test code excluded)
    if (!isWholeTestFile && !rel.startsWith("backend/src/data/session_store/") && !OLD_SESSION_FILE_ALLOW.has(rel)) {
      for (let idx = 0; idx < parsed.cleanLines.length; idx++) {
        if (!parsed.isTestLines[idx] && OLD_SESSION_FILE_RE.test(parsed.cleanLines[idx])) {
          sessionFileHits.push({ file: rel, line: idx + 1, snippet: parsed.rawLines[idx].trim() });
        }
      }
    }

    // Rule 4 (unit tests inside backend/src): Test data root isolation
    for (let idx = 0; idx < parsed.cleanLines.length; idx++) {
      if (!parsed.isTestLines[idx]) continue;
      scanTestPathLine(rel, idx + 1, parsed.cleanLines[idx], parsed.rawLines[idx], testPathHits);
      scanTestProgramLine(rel, idx + 1, parsed.rawLines[idx], testProgramHits);
    }
  }

  // Rule 4 (integration tests in backend/tests)
  for (const file of integTestFiles) {
    const rel = relPath(file);
    const raw = readNormalized(file);
    const parsed = analyzeRustFile(raw, true);
    for (let idx = 0; idx < parsed.cleanLines.length; idx++) {
      scanTestPathLine(rel, idx + 1, parsed.cleanLines[idx], parsed.rawLines[idx], testPathHits);
      scanTestProgramLine(rel, idx + 1, parsed.rawLines[idx], testProgramHits);
    }
  }

  // Rule 6: a folder uses nothing from a later one. Rule 7: no module uses itself through others.
  const folderOrder = (module) => BACKEND_FOLDERS.indexOf(module.split("::")[0]);
  const graph = new Map(crateRefs.map(({ from }) => [from, new Map()]));
  for (const { rel, from, rawLines, refs } of crateRefs) {
    for (const { module, line } of refs) {
      const snippet = rawLines[line - 1].trim();
      if (module === "*") hiddenHits.push({ file: rel, line, snippet });
      if (module === from || !graph.has(module)) continue;
      const hit = { file: rel, line, snippet: `[${from} -> ${module}] ${snippet}` };
      if (!graph.get(from).has(module)) graph.get(from).set(module, hit);
      if (folderOrder(module) > folderOrder(from)) folderHits.push(hit);
    }
  }
  const reported = new Set();
  for (const module of graph.keys()) {
    if (reported.has(module)) continue;
    const loop = loopThrough(graph, module);
    loop.forEach((m, i) => {
      reported.add(m);
      cycleHits.push(graph.get(m).get(loop[(i + 1) % loop.length]));
    });
  }

  return { legacyHits, testPathHits, sessionFileHits, lineHits, lineRatchetStats, folderHits, cycleHits, hiddenHits, testProgramHits, srcCount: srcFiles.length, testCount: integTestFiles.length };
}

// Making a file executable, and shell loops that only end when someone ends them.
const TEST_PROGRAM_RE = /set_executable\(|mode\(0o7[0-7]{2}\)|while (?::|true); *do|while \[[^\]]*\]; *do sleep/;

/** Rule 8: fake programs of tests come from backend/src/base/testkit/fake_program.rs. */
function scanTestProgramLine(rel, line, rawLine, hits) {
  if (TEST_PROGRAM_RE.test(rawLine)) hits.push({ file: rel, line, snippet: rawLine.trim() });
}

function scanTestPathLine(rel, lineNo, cleanLine, rawLine, hits) {
  // Narrow exemption: backend/src/setup/logs.rs::bundle_is_safe_to_share verifies that home-dir redaction
  // converts `{home}/ZenoData/x` into the literal redacted display string `"~/ZenoData/x"`.
  const effectiveLine =
    rel === "backend/src/setup/logs.rs"
      ? cleanLine.replace(/"~\/ZenoData\/x"/g, '"<redacted-assertion>"')
      : cleanLine;

  for (const rule of TEST_REAL_PATH_RULES) {
    rule.re.lastIndex = 0;
    let m;
    while ((m = rule.re.exec(effectiveLine)) !== null) {
      hits.push({
        file: rel,
        line: lineNo,
        snippet: `[${rule.label}] ${rawLine.trim()}`,
      });
    }
  }
}

// ---------------------------------------------------------------------------
// 5. Frontend structured toast regression guard
// ---------------------------------------------------------------------------
function extractBalancedBlock(text, openIdx, openCh, closeCh) {
  let depth = 0;
  let i = openIdx;
  const n = text.length;
  while (i < n) {
    const c = text[i];
    if (c === '"' || c === "'" || c === "`") {
      const q = c;
      i++;
      while (i < n && text[i] !== q) {
        if (text[i] === "\\" && i + 1 < n) { i += 2; continue; }
        if (q !== "`" && text[i] === "\n") break;
        i++;
      }
      i++;
      continue;
    }
    if (c === openCh) depth++;
    else if (c === closeCh) {
      depth--;
      if (depth === 0) return { start: openIdx, end: i + 1, text: text.slice(openIdx, i + 1) };
    }
    i++;
  }
  return null;
}

function checkStructuredToast() {
  const hits = [];
  const toastPath = join(root, "web/src/utils/toast.ts");

  if (!existsSync(toastPath)) {
    hits.push({ file: "web/src/utils/toast.ts", line: 1, snippet: "Missing structured toast contract file" });
    return hits;
  }

  const toastRaw = readNormalized(toastPath);
  const toastClean = stripJsComments(toastRaw);
  const toastRawLines = toastRaw.split("\n");
  const toastCleanLines = toastClean.split("\n");

  if (!/\bexport\s+type\s+ToastTone\b/.test(toastClean) || !/\bexport\s+interface\s+ToastOptions\b/.test(toastClean)) {
    hits.push({
      file: "web/src/utils/toast.ts",
      line: 1,
      snippet: "web/src/utils/toast.ts must export ToastTone and ToastOptions",
    });
  }

  // toast.ts must stay free of regex/keyword tone-guessing helpers.
  const toastHeuristicRe = /\.test\s*\(|\bnew\s+RegExp\b|\.(?:match|includes)\s*\(|\b(?:infer|guess|detect|classify)(?:Toast)?Tone\b/i;
  for (let idx = 0; idx < toastCleanLines.length; idx++) {
    if (toastHeuristicRe.test(toastCleanLines[idx])) {
      hits.push({
        file: "web/src/utils/toast.ts",
        line: idx + 1,
        snippet: toastRawLines[idx].trim(),
      });
    }
  }

  // App.tsx showToast dispatcher must dispatch solely on explicit ToastOptions.tone (no message-text heuristics).
  const appPath = join(root, "web/src/App.tsx");
  if (existsSync(appPath)) {
    const appRaw = readNormalized(appPath);
    const appClean = stripJsComments(appRaw);
    const appRawLines = appRaw.split("\n");
    const m = /\bconst\s+showToast\s*=/.exec(appClean);
    if (m) {
      const braceIdx = appClean.indexOf("{", m.index);
      const block = braceIdx >= 0 ? extractBalancedBlock(appClean, braceIdx, "{", "}") : null;
      if (block) {
        const startLine = lineNumberAt(appClean, block.start);
        const blockLines = block.text.split("\n");
        const dispatchHeuristicRe = /\.test\s*\(|\bnew\s+RegExp\b|\bmsg\s*\.\s*(?:match|includes|startsWith|endsWith)\s*\(/;
        for (let idx = 0; idx < blockLines.length; idx++) {
          if (dispatchHeuristicRe.test(blockLines[idx])) {
            const ln = startLine + idx;
            hits.push({
              file: "web/src/App.tsx",
              line: ln,
              snippet: appRawLines[ln - 1].trim(),
            });
          }
        }
      }
    }
  }

  // Across web/src, block reintroducing toast-tone guessing functions or inline regex->toast.<tone> branches.
  const webFiles = walk(join(root, "web/src"), (name) => /\.(tsx?|mts)$/.test(name) && !name.endsWith(".d.ts"));
  const globalToastHelperRe = /\b(?:function|const|let)\s+(?:infer|guess|detect|classify)ToastTone\b/i;
  const inlineRegexToastRe = /(?:\/(?:\\.|[^/\n\\])+\/[gimsuy]*\s*\.\s*test\s*\([^)]*\)|\bnew\s+RegExp\b[^;\n]*\.\s*test\s*\([^)]*\))[^\n]*(?:toast\.(?:error|warning|success|info)\s*\(|tone\s*:\s*["'](?:error|warning|success)["'])/;

  for (const file of webFiles) {
    const rel = relPath(file);
    if (rel === "web/src/utils/toast.ts") continue;
    const raw = readNormalized(file);
    const rawLines = raw.split("\n");
    const cleanLines = stripJsComments(raw).split("\n");
    for (let idx = 0; idx < cleanLines.length; idx++) {
      const line = cleanLines[idx];
      if (globalToastHelperRe.test(line) || inlineRegexToastRe.test(line)) {
        hits.push({
          file: rel,
          line: idx + 1,
          snippet: rawLines[idx].trim(),
        });
      }
    }
  }

  // Deduplicate by file:line when both showToast block check and global scan match the same line.
  const seen = new Set();
  return hits.filter((h) => {
    const key = `${h.file}:${h.line}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

// ---------------------------------------------------------------------------
// 6a. Desktop i18n zh-CN / en key & placeholder parity
// ---------------------------------------------------------------------------
function checkDesktopI18n() {
  const hits = [];
  const file = join(root, "desktop/src/main/i18n.ts");
  const rel = "desktop/src/main/i18n.ts";

  if (!existsSync(file)) {
    hits.push({ file: rel, line: 1, snippet: "Missing desktop/src/main/i18n.ts" });
    return { hits, keyCount: 0 };
  }

  const raw = readNormalized(file);
  const clean = stripJsComments(raw);
  const dictMatch = /\bconst\s+DICT\b[^=]*=\s*\{/.exec(clean);
  if (!dictMatch) {
    hits.push({ file: rel, line: 1, snippet: "Could not locate `const DICT = { ... }` in desktop/src/main/i18n.ts" });
    return { hits, keyCount: 0 };
  }

  const braceIdx = clean.indexOf("{", dictMatch.index);
  const block = extractBalancedBlock(clean, braceIdx, "{", "}");
  if (!block) {
    hits.push({ file: rel, line: lineNumberAt(clean, braceIdx), snippet: "Unclosed DICT object block" });
    return { hits, keyCount: 0 };
  }

  const body = block.text.slice(1, -1);
  const bodyOffset = block.start + 1;

  // Support either tuple entries (`"key": [zh, en]`) or separate locale objects (`"zh-CN": {...}, "en": {...}`).
  if (/^\s*["'](?:zh-CN|en)["']\s*:\s*\{/m.test(body)) {
    const localeMaps = new Map();
    const locRe = /["'](zh-CN|en)["']\s*:\s*\{/g;
    let lm;
    while ((lm = locRe.exec(body)) !== null) {
      const locBrace = body.indexOf("{", lm.index);
      const locBlock = extractBalancedBlock(body, locBrace, "{", "}");
      if (!locBlock) continue;
      const keys = new Map();
      const kRe = /["']([^"']+)["']\s*:\s*(["'])((?:\\.|(?!\2)[^\\\n])*)\2/g;
      let km;
      while ((km = kRe.exec(locBlock.text)) !== null) {
        const line = lineNumberAt(clean, bodyOffset + locBlock.start + km.index);
        if (keys.has(km[1])) {
          hits.push({ file: rel, line, snippet: `Duplicate key "${km[1]}" in locale ${lm[1]}` });
        }
        keys.set(km[1], { val: km[3], line });
      }
      localeMaps.set(lm[1], keys);
    }
    const zh = localeMaps.get("zh-CN") ?? new Map();
    const en = localeMaps.get("en") ?? new Map();
    if (zh.size === 0 || en.size === 0) {
      hits.push({ file: rel, line: lineNumberAt(clean, braceIdx), snippet: "Missing zh-CN or en locale table in DICT" });
      return { hits, keyCount: 0 };
    }
    for (const [k, info] of zh) {
      if (!en.has(k)) {
        hits.push({ file: rel, line: info.line, snippet: `Key "${k}" present in zh-CN but missing in en` });
      }
    }
    for (const [k, info] of en) {
      if (!zh.has(k)) {
        hits.push({ file: rel, line: info.line, snippet: `Key "${k}" present in en but missing in zh-CN` });
      }
    }
    return { hits, keyCount: zh.size };
  }

  // Standard tuple layout: `"key": ["zh", "en"],`
  const seen = new Set();
  const entryRe = /(["'])([^"'\n]+)\1\s*:\s*\[/g;
  let em;
  while ((em = entryRe.exec(body)) !== null) {
    const key = em[2];
    const line = lineNumberAt(clean, bodyOffset + em.index);
    const arrStart = body.indexOf("[", em.index + em[0].length - 1);
    const arrBlock = extractBalancedBlock(body, arrStart, "[", "]");
    if (!arrBlock) {
      hits.push({ file: rel, line, snippet: `Key "${key}": unclosed tuple array` });
      continue;
    }
    if (seen.has(key)) {
      hits.push({ file: rel, line, snippet: `Duplicate i18n key "${key}"` });
    }
    seen.add(key);

    // Extract top-level string literals inside `[ ... ]`
    const elems = [];
    const inner = arrBlock.text.slice(1, -1);
    const strRe = /(["'`])((?:\\.|(?!\1)[^\\])*)\1/g;
    let sm;
    while ((sm = strRe.exec(inner)) !== null) {
      elems.push(sm[2]);
    }
    if (elems.length !== 2) {
      hits.push({
        file: rel,
        line,
        snippet: `Key "${key}": expected [zh-CN, en] 2-tuple, found ${elems.length} string(s)`,
      });
      continue;
    }
    const [zhText, enText] = elems;
    if (!zhText.trim()) {
      hits.push({ file: rel, line, snippet: `Key "${key}": empty zh-CN translation` });
    }
    if (!enText.trim()) {
      hits.push({ file: rel, line, snippet: `Key "${key}": empty en translation` });
    }
    const ph = (s) => [...new Set([...s.matchAll(/\{(\w+)\}/g)].map((x) => x[1]))].sort();
    const zhPh = ph(zhText);
    const enPh = ph(enText);
    if (zhPh.join(",") !== enPh.join(",")) {
      hits.push({
        file: rel,
        line,
        snippet: `Key "${key}": placeholder mismatch (zh-CN: [${zhPh.join(", ")}], en: [${enPh.join(", ")}])`,
      });
    }
  }

  if (seen.size === 0) {
    hits.push({ file: rel, line: lineNumberAt(clean, braceIdx), snippet: "No i18n entries parsed from DICT" });
  }

  return { hits, keyCount: seen.size };
}

// ---------------------------------------------------------------------------
// 6b. Desktop sensitive console.log/info/debug check
// ---------------------------------------------------------------------------
// Extract non-literal code expressions (including `${...}` template interpolations) and flag
// sensitive variable names or labeled template interpolations (e.g. `token=${v}`).
function findSensitiveLogTokens(argExpr) {
  const found = [];
  let i = 0;
  const n = argExpr.length;

  function scanCodeSegment(seg) {
    for (const m of seg.matchAll(/\b[A-Za-z_$][A-Za-z0-9_$]*\b/g)) {
      if (SENSITIVE_IDENT_RE.test(m[0])) found.push(m[0]);
    }
  }

  let buf = "";
  while (i < n) {
    const c = argExpr[i];
    if (c === '"' || c === "'") {
      scanCodeSegment(buf);
      buf = "";
      const q = c;
      i++;
      while (i < n && argExpr[i] !== q) {
        if (argExpr[i] === "\\" && i + 1 < n) { i += 2; continue; }
        if (argExpr[i] === "\n") break;
        i++;
      }
      i++;
      continue;
    }
    if (c === "`") {
      scanCodeSegment(buf);
      buf = "";
      i++;
      let literalChunk = "";
      while (i < n && argExpr[i] !== "`") {
        if (argExpr[i] === "\\" && i + 1 < n) {
          literalChunk += argExpr[i] + argExpr[i + 1];
          i += 2;
          continue;
        }
        if (argExpr[i] === "$" && argExpr[i + 1] === "{") {
          const exprBlock = extractBalancedBlock(argExpr, i + 1, "{", "}");
          if (!exprBlock) break;
          const exprInner = exprBlock.text.slice(1, -1);
          const beforeCount = found.length;
          for (const tok of findSensitiveLogTokens(exprInner)) found.push(tok);
          if (found.length === beforeCount && SENSITIVE_TEMPLATE_LABEL_RE.test(literalChunk)) {
            found.push(`${literalChunk.trim().slice(-20)}\${${exprInner.trim()}}`);
          }
          literalChunk = "";
          i = exprBlock.end;
          continue;
        }
        literalChunk += argExpr[i++];
      }
      i++;
      continue;
    }
    buf += c;
    i++;
  }
  scanCodeSegment(buf);
  return [...new Set(found)];
}

function checkDesktopSensitiveLogs() {
  const hits = [];
  const mainDir = join(root, "desktop/src/main");
  const files = walk(mainDir, (name) => /\.(tsx?|mts|mjs|js)$/.test(name) && !name.endsWith(".d.ts"));

  for (const file of files) {
    const rel = relPath(file);
    const raw = readNormalized(file);
    const rawLines = raw.split("\n");
    const clean = stripJsComments(raw);

    const callRe = /\bconsole\.(log|info|debug)\s*\(/g;
    let m;
    while ((m = callRe.exec(clean)) !== null) {
      const openParenIdx = clean.indexOf("(", m.index);
      const callBlock = extractBalancedBlock(clean, openParenIdx, "(", ")");
      if (!callBlock) continue;
      const argText = callBlock.text.slice(1, -1);
      const tokens = findSensitiveLogTokens(argText);
      if (tokens.length > 0) {
        const line = lineNumberAt(clean, m.index);
        hits.push({
          file: rel,
          line,
          snippet: `[${tokens.join(", ")}] ${rawLines[line - 1].trim()}`,
        });
      }
    }
  }

  return { hits, fileCount: files.length };
}

// ---------------------------------------------------------------------------
// Execute all rules & report
// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// 8. Former project name anywhere in the repository (tracked and new files)
// ---------------------------------------------------------------------------
function checkLegacyName() {
  const hits = [];
  const files = execFileSync("git", ["ls-files", "-z", "-co", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: Infinity });
  for (const file of new Set(files.split("\0").filter(Boolean))) {
    if (LEGACY_NAME_ALLOW_FILES.has(file)) continue;
    const abs = join(root, file);
    if (!existsSync(abs) || !statSync(abs).isFile()) continue;
    const text = readNormalized(abs);
    if (text.includes("\0") || !text.toLowerCase().includes(LEGACY_NAME)) continue;
    text.split("\n").forEach((line, idx) => {
      if (line.replace(LEGACY_NAME_ALLOW_TOKENS_RE, "").toLowerCase().includes(LEGACY_NAME)) {
        hits.push({ file, line: idx + 1, snippet: line.trim() });
      }
    });
  }
  return hits;
}

const promptsHits = checkPromptsSync();
const backend = checkBackend();
const toastHits = checkStructuredToast();
const desktopI18n = checkDesktopI18n();
const desktopLogs = checkDesktopSensitiveLogs();
const legacyNameHits = checkLegacyName();

const STRICT_RULES = [
  {
    id: "prompts-sync",
    title: "Prompt zh-CN / en file & {placeholder} parity",
    hits: promptsHits,
    max: 0,
    fix: "Keep scripts/prompts/zh-CN/ and scripts/prompts/en/ file sets and {placeholder} sets identical; update both locales together.",
  },
  {
    id: "backend-legacy-prefix",
    title: "Legacy env/tool prefix outside backend/src/base/legacy.rs and tests",
    hits: backend.legacyHits,
    max: 0,
    fix: "Keep legacy env/tool name compatibility strictly inside backend/src/base/legacy.rs (and test code); use ZENO_* / zeno_* elsewhere.",
  },
  {
    id: "backend-test-data-root",
    title: "Hardcoded real user data root / home path in backend tests",
    hits: backend.testPathHits,
    max: 0,
    fix: "Use tempfile::TempDir, crate::util::test_root(), or crate::testkit::root_with_domains() instead of ~/ZenoData or real home paths.",
  },
  {
    id: "backend-session-files",
    title: "Old conversation files read or written outside backend/src/data/session_store/",
    hits: backend.sessionFileHits,
    max: 0,
    fix: "Read and write chats and task sessions through crate::session_store (state/zeno.db); only runner_sessions/<id>/turns/ is still a directory.",
  },
  {
    id: "backend-folders",
    title: "Backend modules outside the folders of backend/src, or using a later folder",
    hits: backend.folderHits,
    max: 0,
    fix: "Put the module into the folder it belongs to; a folder may use only itself and the ones before it in BACKEND_FOLDERS (scripts/check-guardrails.mjs): move the code that needs the upper module up, or the shared part down.",
  },
  {
    id: "backend-module-cycle",
    title: "Backend modules that use each other",
    hits: backend.cycleHits,
    max: 0,
    fix: "The uses listed below form a loop. Return the value to the caller, pass in what is needed, or move the shared part into a module below both.",
  },
  {
    id: "backend-hidden-uses",
    title: "Uses of the crate that hide which modules they mean",
    hits: backend.hiddenHits,
    max: 0,
    fix: "Write `crate::<folder>::<module>`: with `use crate as x`, `use crate::<folder>`, `crate::*`, `zeno::`, a module's name used in lib.rs or a folder's mod.rs, or `#[macro_export]`, backend-folders and backend-module-cycle cannot see the use.",
  },
  {
    id: "backend-test-programs",
    title: "Fake programs of backend tests made by hand, or waiting without end",
    hits: backend.testProgramHits,
    max: 0,
    fix: "Write them with `testkit::write_exec_script` / `write_fake_program` (macOS checks every new executable for seconds, longer than the limits under test) and wait with `wait_until` (backend/src/base/testkit/fake_program.sh), which gives up.",
  },
  {
    id: "web-structured-toast",
    title: "Structured toast tone contract (no regex tone guessing)",
    hits: toastHits,
    max: 0,
    fix: "Pass explicit ToastOptions ({ tone: 'error' | 'warning' | 'success' }) via web/src/utils/toast.ts instead of matching message text with regexes.",
  },
  {
    id: "desktop-i18n-sync",
    title: "Desktop i18n zh-CN / en key & {placeholder} parity",
    hits: desktopI18n.hits,
    max: 0,
    fix: "Keep every key in desktop/src/main/i18n.ts paired with non-empty [zh-CN, en] strings and identical {placeholder} sets.",
  },
  {
    id: "desktop-sensitive-logs",
    title: "Sensitive variables logged via console.log/info/debug in desktop/src/main/",
    hits: desktopLogs.hits,
    max: 0,
    fix: "Do not pass token/cookie/password/secret variables to console.log/info/debug; redact values or log only non-sensitive metadata.",
  },
  {
    id: "legacy-name",
    title: "Former project name outside its compatibility sites",
    hits: legacyNameHits,
    max: 0,
    fix: "Use the current name; compatibility code belongs in the files of LEGACY_NAME_ALLOW_FILES (scripts/check-guardrails.mjs), see docs/MIGRATING.md.",
  },
];

const RATCHET_RULES = [
  {
    id: "backend-file-lines",
    title: `Non-test backend/src/**/*.rs line cap (${BACKEND_MAX_LINES} max + per-file ratchets)`,
    hits: backend.lineHits,
    max: 0,
    fix: `Split large modules so non-test backend/src/**/*.rs files stay <= ${BACKEND_MAX_LINES} lines and ratcheted legacy files never grow above BACKEND_FILE_LINE_RATCHET in scripts/check-guardrails.mjs.`,
  },
];

const failures = [];

function printGroup(heading, rules) {
  console.log(heading);
  for (const rule of rules) {
    const count = rule.hits.length;
    const failed = count > rule.max;
    if (failed) failures.push(rule);
    const status = failed ? "FAIL" : "PASS";
    const ratio = `${String(count).padStart(4)} / ${rule.max}`;
    console.log(`  ${status}  ${rule.id.padEnd(24)} ${ratio}`);
  }
}

console.log(
  `Zeno repo guardrails (backend: ${backend.srcCount} src + ${backend.testCount} tests, desktop: ${desktopLogs.fileCount} main files, ${desktopI18n.keyCount} i18n keys):\n`
);
printGroup("Strict (must be 0):", STRICT_RULES);
console.log();
printGroup("Ratchet (no net increase):", RATCHET_RULES);

const shrinkable = backend.lineRatchetStats.filter((s) => s.lines < s.limit);
if (shrinkable.length > 0 || verbose) {
  console.log("\nBackend large-file ratchet baselines:");
  for (const s of backend.lineRatchetStats) {
    const delta = s.limit - s.lines;
    const note = delta > 0 ? `  (${delta} below ceiling — lower baseline in scripts/check-guardrails.mjs)` : "";
    console.log(`        ${String(s.lines).padStart(4)} / ${String(s.limit).padEnd(4)}  ${s.file}${note}`);
  }
}

if (failures.length > 0) {
  console.error("");
  for (const rule of failures) {
    console.error(`FAIL [${rule.id}] ${rule.title}: ${rule.hits.length} violation(s)`);
    console.error(`  Fix: ${rule.fix}`);
    for (const h of rule.hits) {
      console.error(`  ${h.file}:${h.line}  ${h.snippet.slice(0, 140)}`);
    }
    console.error("");
  }
  console.error(`check-guardrails: ${failures.length} rule(s) failed`);
  process.exit(1);
}
