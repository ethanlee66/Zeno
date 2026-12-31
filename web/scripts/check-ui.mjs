#!/usr/bin/env node
// Enforce Zeno Web UI guardrails across web/src (strict-zero rules + ratchet baselines).
// Usage: node scripts/check-ui.mjs [--verbose]
// Exits 1 if any strict-zero rule has violations or any ratchet rule exceeds its ceiling.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(root, "src");
const verbose = process.argv.includes("--verbose");

const STRICT_RULES = [
  {
    id: "arbitrary-font-size",
    title: "Arbitrary px/rem font size (text-[...px/rem])",
    pattern: /\btext-\[[0-9.]+(?:px|rem)\]/g,
    max: 0,
    fix: "Use the 5 font-size tokens in web/src/index.css (text-xl / text-base / text-sm / text-xs / text-2xs); see web/AGENTS.md §1.",
  },
  {
    id: "native-controls",
    title: "Browser-native form/dialog controls",
    pattern: /<select\b|<dialog\b|\btype\s*=\s*(?:["'](checkbox|radio|date|time|datetime-local|color|range)["']|\{\s*["'](checkbox|radio|date|time|datetime-local|color|range)["']\s*\})|\bwindow\.(confirm|alert|prompt)\b/g,
    max: 0,
    fix: "Replace with Radix-based primitives in web/src/components/ui/ (Select / Checkbox / Switch / Calendar / TimePicker / ColorPicker / Dialog / useConfirm / onToast); see web/AGENTS.md §3.",
  },
  {
    id: "ring-inset",
    title: "Tailwind v4 ring-inset pitfall (overrides --tw-ring-color)",
    pattern: /\bring-inset\b/g,
    max: 0,
    fix: "Replace ring-inset with shadow-[inset_0_0_0_1px_...] or standard border; see web/AGENTS.md §5.",
  },
];

const ROOT_COLOR_RULE = {
  id: "root-color-tokens",
  title: "Color utility whose variable is not declared on :root",
  max: 0,
  fix: "Declare the variable in a plain `:root { }` block. Scoped to a container class, border-*/text-*/bg-* lose their color in every component outside it (borders turn black).",
};

// Ratchet ceilings: counts may only decrease, never increase.
// When cleaning legacy sites, lower the corresponding `max` here in the same PR.
const RATCHET_RULES = [
  {
    id: "slate-palette",
    title: "Legacy slate-* neutral palette",
    pattern: /\bslate-\d+\b/g,
    max: 0,
    fix: "Use the warm stone-* scale and semantic tokens in web/src/theme.css instead of slate-*; see web/AGENTS.md §2.",
  },
  {
    id: "rounded-2xl",
    title: "Legacy rounded-2xl container radius",
    pattern: /\brounded-2xl\b/g,
    max: 16,
    fix: "Prefer rounded-xl for new cards/containers (or reuse Dialog/ConfirmDialog); do not increase rounded-2xl count.",
  },
  {
    id: "use-effect",
    title: "useEffect() call count",
    pattern: /\buseEffect\s*\(/g,
    max: 178,
    fix: "Compute derived state during render and place event side effects in event handlers; do not net-increase useEffect(.",
  },
  {
    id: "raw-timers",
    title: "Raw timer/rAF calls (setTimeout / requestAnimationFrame / setInterval)",
    pattern: /\b(?:setTimeout|requestAnimationFrame|setInterval)\s*\(/g,
    max: 48,
    fix: "Prefer CSS transitions, motion, or state-driven updates over ad-hoc timers; do not net-increase raw timers.",
  },
];

function walk(dir, extension, out = []) {
  for (const name of readdirSync(dir).sort()) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) {
      walk(p, extension, out);
    } else if (extension.test(name) && !name.endsWith(".d.ts")) {
      out.push(p);
    }
  }
  return out;
}

// Every `--color-x: var(--y)` of a Tailwind @theme block needs `--y` in a plain :root block.
function findUnrootedColors(cssFiles) {
  const rooted = new Set();
  const colors = [];
  for (const file of cssFiles) {
    // Blank out comments but keep the line breaks, so line numbers stay exact.
    const css = readFileSync(file, "utf8").replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, " "));
    for (const [, body] of css.matchAll(/(?<=^|[;}])\s*:root\s*\{([^}]*)\}/g)) {
      for (const [, name] of body.matchAll(/(--[\w-]+)\s*:/g)) rooted.add(name);
    }
    for (const theme of css.matchAll(/@theme\b[^{]*\{[^}]*\}/g)) {
      for (const color of theme[0].matchAll(/--color-[\w-]+\s*:\s*var\((--[\w-]+)[^;]*/g)) {
        colors.push({
          file: relative(root, file).replace(/\\/g, "/"),
          line: css.slice(0, theme.index + color.index).split("\n").length,
          variable: color[1],
          snippet: color[0],
        });
      }
    }
  }
  return colors.filter(({ variable }) => !rooted.has(variable));
}

// Strip // and /* */ comments while preserving string literals, escapes, and exact line numbers.
function stripComments(code) {
  let out = "";
  let i = 0;
  const n = code.length;
  while (i < n) {
    const c = code[i];
    const next = code[i + 1];
    if (c === "\\" && i + 1 < n) {
      out += c + next;
      i += 2;
      continue;
    }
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

function scanFiles(files, rules) {
  const results = new Map(rules.map((r) => [r.id, []]));
  for (const file of files) {
    const raw = readFileSync(file, "utf8");
    const rawLines = raw.split("\n");
    const cleanLines = stripComments(raw).split("\n");
    const rel = relative(root, file).replace(/\\/g, "/");
    for (const rule of rules) {
      const hits = results.get(rule.id);
      for (let idx = 0; idx < cleanLines.length; idx++) {
        rule.pattern.lastIndex = 0;
        let m;
        while ((m = rule.pattern.exec(cleanLines[idx])) !== null) {
          hits.push({
            file: rel,
            line: idx + 1,
            match: m[0],
            snippet: rawLines[idx].trim(),
          });
        }
      }
    }
  }
  return results;
}

const files = walk(src, /\.(tsx?|mts)$/);
const allRules = [...STRICT_RULES, ...RATCHET_RULES];
const hitsByRule = scanFiles(files, allRules);
hitsByRule.set(ROOT_COLOR_RULE.id, findUnrootedColors(walk(src, /\.css$/)));
const failures = [];

function printGroup(heading, rules, isRatchet) {
  console.log(heading);
  for (const rule of rules) {
    const hits = hitsByRule.get(rule.id);
    const count = hits.length;
    const failed = count > rule.max;
    if (failed) failures.push({ rule, hits });
    const status = failed ? "FAIL" : "PASS";
    const ratio = `${String(count).padStart(4)} / ${rule.max}`;
    const note = isRatchet && count < rule.max
      ? `  (${rule.max - count} below ceiling — lower max in scripts/check-ui.mjs)`
      : "";
    console.log(`  ${status}  ${rule.id.padEnd(22)} ${ratio}${note}`);
    if (verbose && !failed && count > 0) {
      const byFile = new Map();
      for (const h of hits) byFile.set(h.file, (byFile.get(h.file) ?? 0) + 1);
      const sorted = [...byFile.entries()].sort((a, b) => b[1] - a[1]);
      for (const [f, n] of sorted) console.log(`        ${String(n).padStart(4)}  ${f}`);
    }
  }
}

console.log(`UI guardrails (web/src, ${files.length} files):\n`);
printGroup("Strict (must be 0):", [...STRICT_RULES, ROOT_COLOR_RULE], false);
console.log();
printGroup("Ratchet (no net increase):", RATCHET_RULES, true);

if (failures.length > 0) {
  console.error("");
  for (const { rule, hits } of failures) {
    console.error(`FAIL [${rule.id}] ${rule.title}: ${hits.length} found (max ${rule.max})`);
    console.error(`  Fix: ${rule.fix}`);
    for (const h of hits) {
      console.error(`  ${h.file}:${h.line}  ${h.snippet.slice(0, 120)}`);
    }
    console.error("");
  }
  console.error(`check-ui: ${failures.length} rule(s) failed`);
  process.exit(1);
}
