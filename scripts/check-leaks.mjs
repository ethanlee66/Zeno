#!/usr/bin/env node
// Decide whether commits may be pushed: this repository is public, so every pushed commit is, at once and for good.
// Each commit is checked on its own (message, author, committer, paths, added content), so something a later commit
// removes again is still found. Hits are printed masked: the output ends up in shared logs. Zero external dependencies.
// Usage: node scripts/check-leaks.mjs [options] [<range> | --pre-push <remote url> | --tree]
//   (nothing)           commits of HEAD that are on no remote-tracking branch of origin
//   <range>             commits of a git revision range, e.g. origin/main..HEAD
//   --pre-push <url>    commits and tags git is about to push to <url>; reads the lines git gives a pre-push hook
//   --tree              all files of HEAD instead of commits
//   --patterns <file>   your own patterns. Default: $ZENO_LEAK_PATTERN (one expression), then config/leak_patterns.txt
//                       in $ZENO_ROOT, ~/ZenoData or this checkout. One POSIX ERE per line, `#` starts a comment line;
//                       a line `allow-email: <address>` accepts an address ($ZENO_LEAK_ALLOW_EMAILS: a list of them).
//   --require-patterns  fail when there are no own patterns instead of checking with the generic rules only
// Exits 0 when clean, 1 on a hit or on any error, 2 on wrong usage.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { gunzipSync, inflateRawSync } from "node:zlib";

// The way out for an intended hit: this exact text in exactly these places is not reported. Reviewed like any other code.
const MESSAGES = "commit messages";
const EXCEPTIONS = [
  // Both addresses name the repository owner. The website is linked from the READMEs, git writes the repository into the
  // message of a merge.
  { text: "ethanlee66.github.io/Zeno", places: ["README.md", "README.zh-CN.md", "scripts/check-leaks.mjs"] },
  { text: "github.com/ethanlee66/Zeno", places: [MESSAGES, "scripts/check-leaks.mjs"] },
];

// Addresses that identify no person: GitHub's noreply addresses, reserved example domains, co-author trailers of tools.
const PUBLIC_EMAIL_RE = /^(?:[^@\s]+@users\.noreply\.github\.com|(?:noreply|support)@github\.com|noreply@(?:anthropic|openai)\.com|[^@\s]+@(?:[a-z0-9-]+\.)*example(?:\.[a-z]+)?)$/i;
const GITHUB_LOGIN_RE = /^(?:\d+\+)?([^@+]+)@users\.noreply\.github\.com$/i;

// Documentation placeholders such as /Users/you/ or /home/<name>/ are masked first, so they are no hits.
const PLACEHOLDER_NAME = String.raw`(?:you|your-?name|username|user|me|<[^/\\>\n]+>|\$USER|\$\{USER\})`;
const PLACEHOLDER_RE = new RegExp(String.raw`/(?:Users|home)/${PLACEHOLDER_NAME}/|[A-Za-z]:\\{1,2}Users\\{1,2}${PLACEHOLDER_NAME}\\`, "g");

// Spelled so that this file is no hit of its own rules.
const GENERIC_RULES = [
  { name: "home directory", source: String.raw`/(?:Users|home)/[A-Za-z0-9._-]+/|[A-Za-z]:\\{1,2}Users\\{1,2}[A-Za-z0-9._-]+\\` },
  { name: "private key", source: "BEGIN [A-Z ]*PRIVATE[ ]KEY" },
];
// Only for file contents; a commit message may name what it removes.
const CONTENT_RULES = [
  { name: "marker of a private block (private code does not belong here)", source: "zeno:[p]rivate-" },
  {
    name: "former built-in WeChat reader (WeChat is read by plugins outside this repository)",
    source: "[w]echat-keys|[w]xquery3|integrations/[w]xvault3|[W]XVAULT3_|share/[w]xvault3|backend/src/(?:[a-z]+/)?[v]ault",
  },
];

// Personal data belongs in the data root, never in the repository, whatever it contains. .gitignore covers the same paths.
const PATH_RULES = [
  { name: "personal data (deployment config)", re: /^config\/(?:[^/]+\.json|projects\.yaml|leak_patterns\.txt)$/i, except: /\.example\.json$/ },
  { name: "personal data (local agent rules)", re: /^(?:CLAUDE\.local\.md|AGENTS\.md|GEMINI\.md|\.agents(?:\/.*)?)$/i },
  { name: "personal data (data root directory)", re: /^(?:state|briefs|skills\/local|todos\/archive|memory\/domains|memory\/archive)(?:\/|$)/i },
  { name: "personal data (to-dos)", re: /^todos\/[^/]+\.md$/i, except: /^todos\/README\.md$/ },
  { name: "personal data (memory)", re: /^memory\/[^/]+\.md$/i, except: /\.example\.md$/ },
  { name: "personal data (collected messages)", re: /^inbox(?:\/|$)/i, except: /^inbox\/wechat\/(?:README\.md|buckets\.example\.json)$/ },
  { name: "database", re: /\.(?:sqlite3?|db)(?:-wal|-shm|-journal)?$/i, except: /^backend\/tests\/fixtures\// },
  { name: "secrets file", re: /(?:^|\/)\.env(?:\.[^/]*)?$|\.(?:p12|jks|keystore)$/i, except: /(?:^|\/)\.env\.example$/ },
  {
    name: "former built-in WeChat reader",
    re: /^(?:backend\/(?:src\/(?:[a-z]+\/)?vault|src\/bin\/[w]xquery3\.rs|tests\/vault\.rs|tests\/fixtures\/(?:vault|crypto))|integrations\/wxvault3|scripts\/[w]xquery3|config\/wxvault3\.example\.json)(?:\/|$)/i,
  },
];

const BATCH_BYTES = 64 * 1024 * 1024;
const MAX_UNPACKED_BYTES = 256 * 1024 * 1024;
const MAX_ARCHIVE_DEPTH = 4;
const MAX_PRINTED = 50;
const POSIX_CLASSES = {
  alpha: "A-Za-z", digit: "0-9", alnum: "A-Za-z0-9", upper: "A-Z", lower: "a-z", xdigit: "0-9A-Fa-f",
  space: " \\t\\r\\v\\f", blank: " \\t", punct: "!-\\/:-@\\[-`\\{-~",
};

class UsageError extends Error {}

function git(args, input) {
  const res = spawnSync("git", args, { input, maxBuffer: Infinity, env: { ...process.env, GIT_NO_REPLACE_OBJECTS: "1" } });
  if (res.error) throw new Error(`git ${args[0]}: ${res.error.message}`);
  if (res.status !== 0) throw new Error(`git ${args[0]} failed (${res.status ?? res.signal}): ${res.stderr.toString().trim()}`);
  return res.stdout;
}

// --- Patterns -------------------------------------------------------------------------------------------------------

/** Translate a POSIX ERE to JavaScript. What the two read differently, or ERE leaves undefined, is an error. */
function ereToJs(ere) {
  const chars = [...ere];
  const literal = (c) => (/[\\^$.*+?()[\]{}|/]/.test(c) ? `\\${c}` : c);
  let out = "";
  let depth = 0;
  let canRepeat = false;
  let i = 0;

  const bracket = () => {
    i++;
    const negated = chars[i] === "^";
    if (negated) i++;
    let set = "";
    for (let first = true; ; first = false) {
      const c = chars[i];
      if (c === undefined) throw new Error("unclosed [");
      if (c === "]" && !first) break;
      if (c === "[" && [":", ".", "="].includes(chars[i + 1])) {
        const cls = /^\[:([a-z]+):\]/.exec(chars.slice(i, i + 12).join(""));
        if (!cls || !Object.hasOwn(POSIX_CLASSES, cls[1])) throw new Error("unsupported [: :], [. .] or [= =] class");
        set += POSIX_CLASSES[cls[1]];
        i += cls[0].length;
        continue;
      }
      // Some tools read a backslash in brackets as an escape, POSIX as itself.
      if (c === "\\") throw new Error("backslash inside [ ]");
      const isRange = c === "-" && !first && chars[i + 1] !== "]";
      set += isRange ? "-" : c === "-" ? "\\-" : literal(c);
      i++;
    }
    i++;
    return negated ? `[^${set}\\n]` : `[${set}]`;
  };

  while (i < chars.length) {
    const c = chars[i];
    if (c === "[") {
      out += bracket();
      canRepeat = true;
      continue;
    }
    if (c === "*" || c === "+" || c === "?" || c === "{") {
      if (!canRepeat) throw new Error(`"${c}" without anything to repeat`);
      const interval = c === "{" ? /^\{\d+(?:,\d*)?\}/.exec(chars.slice(i).join("")) : [c];
      if (!interval) throw new Error('"{" that starts no repeat count');
      out += interval[0];
      i += interval[0].length;
      canRepeat = false;
      continue;
    }
    if (c === "\\") {
      const next = chars[++i];
      if (next === undefined) throw new Error("backslash at the end");
      if (!/[\\^$.*+?()[\]{}|/-]/.test(next)) throw new Error("unsupported backslash escape; only punctuation can be escaped");
      out += next === "-" ? "-" : literal(next);
      canRepeat = true;
    } else if (c === "(" || c === "|") {
      if ([undefined, "|", ")"].includes(chars[i + 1]) || (c === "|" && [undefined, "(", "|"].includes(chars[i - 1]) && chars[i - 2] !== "\\")) {
        throw new Error("empty alternative or group");
      }
      if (c === "(") depth++;
      out += c === "(" ? "(?:" : "|";
      canRepeat = false;
    } else if (c === ")") {
      if (--depth < 0) throw new Error('")" without "("');
      out += ")";
      canRepeat = true;
    } else if (c === "^" || c === "$") {
      out += c === "^" ? "(?<![^\\n])" : "(?![^\\n])";
      canRepeat = false;
    } else {
      out += c === "." ? "[^\\n]" : literal(c);
      canRepeat = true;
    }
    i++;
  }
  if (depth > 0) throw new Error('"(" without ")"');
  if (new RegExp(out, "u").test("")) throw new Error("matches empty text");
  return out;
}

function readOwnPatterns(patternsArg) {
  const inline = process.env.ZENO_LEAK_PATTERN;
  const allowedEmails = new Set((process.env.ZENO_LEAK_ALLOW_EMAILS ?? "").toLowerCase().split(/[\s,]+/).filter(Boolean));
  let lines = [];
  let from = null;
  if (inline && !patternsArg) {
    lines = [inline];
    from = "$ZENO_LEAK_PATTERN";
  } else {
    const candidates = patternsArg
      ? [patternsArg]
      : [process.env.ZENO_ROOT, join(homedir(), "ZenoData"), git(["rev-parse", "--show-toplevel"]).toString().trimEnd()]
          .filter(Boolean)
          .map((dir) => join(dir, "config", "leak_patterns.txt"));
    for (const file of candidates) {
      try {
        lines = readFileSync(file, "utf8").replace(/^\uFEFF/, "").split(/\r?\n/);
        from = "the patterns file";
        break;
      } catch (e) {
        if (patternsArg || e.code !== "ENOENT") throw new Error(`cannot read the patterns file (${e.code})`);
      }
    }
  }
  const rules = [];
  lines.forEach((line, idx) => {
    if (/^\s*(?:#|$)/.test(line)) return;
    const allow = /^allow-email:\s*(\S+)\s*$/i.exec(line);
    if (allow) return void allowedEmails.add(allow[1].toLowerCase());
    // Never print the pattern itself, only where it is.
    try {
      rules.push({ name: `own pattern, line ${idx + 1} of ${from}`, source: ereToJs(line) });
    } catch (e) {
      const reason = e instanceof SyntaxError ? "not a valid expression" : e.message;
      throw new Error(`own pattern, line ${idx + 1} of ${from}: ${reason}`);
    }
  });
  return { rules, allowedEmails };
}

function compile(rules) {
  return {
    any: new RegExp(rules.map((r) => `(?:${r.source})`).join("|"), "u"),
    each: rules.map((r) => ({ name: r.name, re: new RegExp(r.source, "gu") })),
  };
}

// --- Scanning -------------------------------------------------------------------------------------------------------

function maskPlaceholders(text) {
  return text.replace(PLACEHOLDER_RE, "/<placeholder>/");
}

function maskExceptions(text, place) {
  let out = text;
  for (const e of EXCEPTIONS) {
    if (e.places.includes(place)) out = out.split(e.text).reduce((a, b) => a + (/^[\w-]/.test(b) ? e.text : "<exception>") + b);
  }
  return out;
}

/** The shape of a line without its words: letters and digits become `x`, the hit `***`. */
function maskedSnippet(line, start, end) {
  const shape = (s) => s.replace(/[\p{L}\p{N}\p{M}]/gu, "x").replace(/[^\x20-\x7e]/g, "?");
  return `${shape(line.slice(Math.max(0, start - 30), start))}***${shape(line.slice(end, end + 30))}`.trim();
}

/** Hits of `rules` in `text`: one per rule and line, with the whole line for comparing it to the previous version. */
function scanText(text, rules) {
  if (!rules.any.test(text)) return [];
  const masked = maskPlaceholders(text);
  const hits = [];
  for (const { name, re } of rules.each) {
    let line = 1;
    let pos = 0;
    let lastLine = 0;
    for (const m of masked.matchAll(re)) {
      for (let nl; (nl = masked.indexOf("\n", pos)) !== -1 && nl < m.index; pos = nl + 1) line++;
      if (line === lastLine) continue;
      lastLine = line;
      const endOfLine = masked.indexOf("\n", pos);
      const content = masked.slice(pos, endOfLine === -1 ? undefined : endOfLine);
      hits.push({ rule: name, line, content, snippet: maskedSnippet(content, m.index - pos, m.index - pos + m[0].length) });
    }
  }
  return hits;
}

/** Readable text of a file. Of binary data only the readable runs are left: in compressed bytes every short word turns up. */
function decode(buf, isBinary) {
  if (buf[0] === 0xff && buf[1] === 0xfe) return buf.toString("utf16le");
  if (buf[0] === 0xfe && buf[1] === 0xff) return Buffer.from(buf.subarray(0, buf.length & ~1)).swap16().toString("utf16le");
  const text = buf.toString("utf8");
  if (!isBinary && !buf.includes(0)) return text;
  return text.split(/[\p{C}\uFFFD]+/u).filter((run) => run.length >= 8 || /^[^\x00-\x7f]{2,}$/.test(run)).join("\n");
}

/** Entries of a zip archive as [name, data]. Throws on anything it cannot read completely. */
function* zipEntries(buf) {
  const eocd = buf.lastIndexOf(Buffer.from("PK\x05\x06", "latin1"));
  if (eocd < 0) throw new Error("no directory");
  const count = buf.readUInt16LE(eocd + 10);
  let at = buf.readUInt32LE(eocd + 16);
  if (count === 0xffff || at === 0xffffffff) throw new Error("zip64");
  for (let n = 0; n < count; n++) {
    if (buf.readUInt32LE(at) !== 0x02014b50) throw new Error("bad directory");
    const [flags, method] = [buf.readUInt16LE(at + 8), buf.readUInt16LE(at + 10)];
    const size = buf.readUInt32LE(at + 20);
    const [nameLen, extraLen, commentLen] = [28, 30, 32].map((o) => buf.readUInt16LE(at + o));
    const local = buf.readUInt32LE(at + 42);
    const name = buf.toString("utf8", at + 46, at + 46 + nameLen);
    if (flags & 1) throw new Error("encrypted");
    if (buf.readUInt32LE(local) !== 0x04034b50) throw new Error("bad entry");
    const start = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
    if (start + size > buf.length) throw new Error("truncated");
    const packed = buf.subarray(start, start + size);
    if (method !== 0 && method !== 8) throw new Error("unknown compression");
    yield [name, method === 0 ? packed : inflateRawSync(packed, { maxOutputLength: MAX_UNPACKED_BYTES })];
    at += 46 + nameLen + extraLen + commentLen;
  }
}

/** Hits in a file's bytes, looking into zip (also docx, jar …) and gzip data. */
function scanBytes(buf, rules, depth = 0) {
  const isZip = buf.length > 4 && ["PK\x03\x04", "PK\x05\x06"].includes(buf.toString("latin1", 0, 4));
  const isGzip = buf[0] === 0x1f && buf[1] === 0x8b && buf[2] === 8;
  // The raw bytes too: archives keep names and comments in the clear, images their metadata.
  const hits = scanText(decode(buf, isZip || isGzip), rules);
  // Lines are only lines in a text file.
  if (isZip || isGzip || buf.includes(0)) for (const h of hits) h.line = 0;
  if (!isZip && !isGzip) return hits;
  try {
    if (depth >= MAX_ARCHIVE_DEPTH) throw new Error("nested too deeply");
    const entries = isZip ? zipEntries(buf) : [["", gunzipSync(buf, { maxOutputLength: MAX_UNPACKED_BYTES })]];
    let n = 0;
    for (const [, data] of entries) {
      n++;
      hits.push(...scanBytes(data, rules, depth + 1).map((h) => ({ ...h, inside: `archive entry ${n}${h.inside ? `, ${h.inside}` : ""}` })));
    }
  } catch (e) {
    hits.push({ rule: `archive that cannot be checked (${e.code ?? e.message})`, line: 0, content: null, snippet: "" });
  }
  return hits;
}

// --- Git objects ----------------------------------------------------------------------------------------------------

/** Calls visit(sha, type, data) for every object, reading them in batches of limited size. */
function readObjects(shas, visit) {
  const unique = [...new Set(shas)];
  if (unique.length === 0) return;
  const sizes = git(["cat-file", "--batch-check"], unique.join("\n") + "\n").toString().trimEnd().split("\n");
  let batch = [];
  let bytes = 0;
  const flush = () => {
    if (batch.length === 0) return;
    const out = git(["cat-file", "--batch"], batch.join("\n") + "\n");
    let at = 0;
    for (const sha of batch) {
      const nl = out.indexOf(10, at);
      const [gotSha, type, size] = out.toString("latin1", at, nl).split(" ");
      if (gotSha !== sha || !/^\d+$/.test(size ?? "")) throw new Error(`cannot read git object ${sha}`);
      visit(sha, type, out.subarray(nl + 1, nl + 1 + Number(size)));
      at = nl + 1 + Number(size) + 1;
    }
    batch = [];
    bytes = 0;
  };
  unique.forEach((sha, i) => {
    const [gotSha, , size] = sizes[i].split(" ");
    if (gotSha !== sha || !/^\d+$/.test(size ?? "")) throw new Error(`cannot read git object ${sha}`);
    if (bytes + Number(size) > BATCH_BYTES) flush();
    batch.push(sha);
    bytes += Number(size);
  });
  flush();
}

/** Files each commit adds or changes; for a merge only those that differ from all its parents. */
function changedFiles(commits) {
  if (commits.length === 0) return [];
  const out = git(["diff-tree", "--stdin", "-r", "-z", "-c", "--raw", "--root", "--no-renames", "--no-abbrev"], commits.join("\n") + "\n");
  // latin1 keeps odd path bytes apart until each path is decoded.
  const tokens = out.toString("latin1").split("\0");
  const files = [];
  let commit = null;
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    if (token === "" && i === tokens.length - 1) break;
    if (/^[0-9a-f]{40,64}$/.test(token)) {
      commit = token;
      continue;
    }
    const parents = /^:*/.exec(token)[0].length;
    const fields = token.slice(parents).split(" ");
    if (parents === 0 || commit === null || fields.length !== 2 * parents + 3 || i + 1 >= tokens.length) throw new Error("unexpected git diff-tree output");
    const path = Buffer.from(tokens[++i], "latin1").toString("utf8");
    const [mode, sha] = [fields[parents], fields[2 * parents + 1]];
    if (mode !== "000000") files.push({ commit, path, mode, sha, before: fields.slice(parents + 1, 2 * parents + 1).filter((s) => !isZero(s)) });
  }
  return files;
}

function treeFiles(rev) {
  return git(["ls-tree", "-r", "-z", rev]).toString("utf8").split("\0").filter(Boolean).map((entry) => {
    const [meta, path] = [entry.slice(0, entry.indexOf("\t")), entry.slice(entry.indexOf("\t") + 1)];
    const [mode, , sha] = meta.split(" ");
    return { commit: null, path, mode, sha, before: [] };
  });
}

function isZero(sha) {
  return /^0+$/.test(sha);
}

// --- Checks ---------------------------------------------------------------------------------------------------------

class Checker {
  constructor({ rules, allowedEmails }) {
    this.allowedEmails = allowedEmails;
    this.textRules = compile([...rules, ...GENERIC_RULES]);
    this.contentRules = compile([...rules, ...GENERIC_RULES, ...CONTENT_RULES]);
    this.findings = [];
  }

  add(where, at, rule, snippet = "") {
    this.findings.push({ where, at, rule, snippet });
  }

  emailAllowed(email) {
    return PUBLIC_EMAIL_RE.test(email) || this.allowedEmails.has(email.toLowerCase());
  }

  /** A name that is part of the GitHub login in the address beside it reveals nothing the address does not. */
  nameIsLogin(name, email) {
    const login = GITHUB_LOGIN_RE.exec(email)?.[1].toLowerCase();
    return login !== undefined && login.includes(name.toLowerCase());
  }

  person(where, role, value) {
    const m = /^(.*?) ?<([^<>]*)>(?: -?\d+ [+-]\d+)?$/s.exec(value);
    if (!m) return this.add(where, role, "unreadable name or address");
    const [, name, email] = m;
    if (!this.emailAllowed(email)) this.add(where, `${role} address`, "email address that is not a noreply address", "***@***");
    if (this.nameIsLogin(name, email)) return;
    for (const h of scanText(name, this.textRules)) this.add(where, `${role} name`, h.rule, h.snippet);
  }

  message(where, text) {
    // Accepted "Name <address>" trailers are taken out first; every other address in <> or in a trailer is a hit.
    const rest = text.replace(/([^\s:<>][^:<>\n]*)?<([^<>\s@]+@[^<>\s]+)>/g, (all, name = "", email) =>
      this.emailAllowed(email) ? (this.nameIsLogin(name.trim(), email) ? "" : name) : all);
    rest.split("\n").forEach((line, i) => {
      if (/<[^<>\s@]+@[^<>\s]+>/.test(line) || (/^[A-Za-z-]+-by:/i.test(line) && /\S@\S/.test(line) && !this.emailAllowed(line.replace(/^.*\s/, "")))) {
        this.add(where, `message:${i + 1}`, "email address that is not a noreply address", "***@***");
      }
    });
    for (const h of scanText(maskExceptions(rest, MESSAGES), this.textRules)) this.add(where, `message:${h.line}`, h.rule, h.snippet);
  }

  /** Commit or annotated tag: headers with people, then the message. */
  object(where, data) {
    const text = data.toString("utf8");
    const split = text.indexOf("\n\n");
    // A signature is random text; the headers of a merged tag (mergetag) are read like a message.
    const headers = (split < 0 ? text : text.slice(0, split)).replace(/^gpgsig(?:-sha256)? .*(?:\n .*)*\n?/gm, "").split("\n");
    for (const header of headers) {
      // Hashes are no text.
      if (/^(?:mergetag | )?(?:tree|parent|object|type|encoding) /.test(header)) continue;
      const person = /^(author|committer|tagger) (.*)$/.exec(header);
      if (person) this.person(where, person[1], person[2]);
      else if (/^ tagger /.test(header)) this.person(where, "merged tag", header.slice(8));
      else this.message(`${where} (header)`, header);
    }
    const body = split < 0 ? "" : text.slice(split + 2);
    this.message(where, body.replace(/^(-----BEGIN (PGP|SSH) SIGNATURE-----\n)(?:[A-Za-z0-9+/=]*\n)+(?=-----END \2 SIGNATURE-----)/gm, "$1"));
  }

  files(files) {
    for (const f of files) {
      f.where = f.commit ? `commit ${f.commit.slice(0, 10)}` : "tree";
      // A path can itself hold what must not be shown.
      f.shown = f.path;
      for (const { re } of this.textRules.each) f.shown = f.shown.replace(re, "***");
      f.shown = f.shown.replace(/\p{C}/gu, "?");
      for (const rule of PATH_RULES) {
        if (rule.re.test(f.path) && !rule.except?.test(f.path)) this.add(f.where, f.shown, rule.name);
      }
      for (const h of scanText(f.path, this.textRules)) this.add(f.where, `path ${f.shown}`, h.rule);
    }

    const blobs = files.filter((f) => f.mode !== "160000");
    const links = new Set(blobs.filter((f) => f.mode === "120000").map((f) => f.sha));
    const absoluteLinks = new Set();
    const hitsOf = new Map();
    readObjects(blobs.map((f) => f.sha), (sha, _type, data) => {
      if (links.has(sha) && /^(?:[/\\~]|[A-Za-z]:)/.test(data.toString("utf8"))) absoluteLinks.add(sha);
      const hits = scanBytes(data, this.contentRules);
      if (hits.length > 0) hitsOf.set(sha, hits);
    });

    // Lines with a hit that the previous version of the file already had are not this commit's doing.
    const suspects = blobs.filter((f) => hitsOf.has(f.sha));
    const oldLines = new Map();
    readObjects(suspects.flatMap((f) => f.before), (sha, _type, data) => {
      oldLines.set(sha, new Set(scanBytes(data, this.contentRules).map((h) => h.content)));
    });
    for (const f of blobs) {
      if (f.mode === "120000" && absoluteLinks.has(f.sha)) this.add(f.where, f.shown, "symlink to an absolute path");
      for (const h of hitsOf.get(f.sha) ?? []) {
        if (h.content !== null && f.before.some((sha) => oldLines.get(sha).has(h.content))) continue;
        if (h.content !== null && !this.contentRules.any.test(maskExceptions(h.content, f.path))) continue;
        this.add(f.where, `${f.shown}${h.line ? `:${h.line}` : ""}${h.inside ? ` (${h.inside})` : ""}`, h.rule, h.snippet);
      }
    }
  }

  commits(shas) {
    readObjects(shas, (sha, type, data) => {
      if (type !== "commit") throw new Error(`${sha} is a ${type}, not a commit`);
      this.object(`commit ${sha.slice(0, 10)}`, data);
    });
    this.files(changedFiles(shas));
  }
}

function listCommits(args, input) {
  return git(["rev-list", "--reverse", "--topo-order", ...args], input).toString().split("\n").filter(Boolean);
}

/** What `git push` is about to publish. The remote itself says what it has: tracking branches can be stale or belong to another URL. */
function checkPush(checker, url) {
  const updates = readFileSync(0, "utf8").split("\n").filter(Boolean).map((line) => {
    const fields = line.split(" ");
    if (fields.length !== 4 || !/^[0-9a-f]{40,64}$/.test(fields[1]) || !/^[0-9a-f]{40,64}$/.test(fields[3])) throw new Error("unexpected pre-push input");
    return { ref: fields[2], sha: fields[1] };
  }).filter((u) => !isZero(u.sha));
  if (updates.length === 0) return 0;

  const remote = git(["ls-remote", "--", url]).toString().split("\n").filter(Boolean).map((l) => l.split("\t")[0]);
  const known = remote.length === 0 ? [] : git(["cat-file", "--batch-check"], remote.join("\n") + "\n").toString().split("\n")
    .map((l) => l.split(" ")).filter(([, type]) => type === "commit" || type === "tag").map(([sha]) => sha);

  const tips = [];
  for (const { ref, sha } of updates) {
    // Branch and tag names are public as well.
    for (const h of scanText(ref, checker.textRules)) checker.add("ref name", h.snippet, h.rule);
    let target = sha;
    for (let type; type !== "commit"; ) {
      const current = target;
      readObjects([current], (_sha, got, data) => {
        type = got;
        if (got === "commit") return;
        if (got !== "tag") throw new Error(`a pushed ref points to a ${got}, which cannot be checked`);
        if (!remote.includes(current)) checker.object(`tag ${current.slice(0, 10)}`, data);
        target = /^object ([0-9a-f]+)$/m.exec(data.toString("latin1"))[1];
      });
    }
    tips.push(target);
  }
  const commits = listCommits(["--stdin"], [...tips, ...known.map((sha) => `^${sha}`)].join("\n") + "\n");
  checker.commits(commits);
  return commits.length;
}

function parseArgs(argv) {
  const opts = { mode: "unpushed", requirePatterns: false, patterns: null, value: null };
  const setMode = (mode, value = null) => {
    if (opts.mode !== "unpushed") throw new UsageError("give only one of <range>, --pre-push and --tree");
    Object.assign(opts, { mode, value });
  };
  const valueOf = (i, name) => {
    if (!argv[i]) throw new UsageError(`${name} needs a value`);
    return argv[i];
  };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--tree") setMode("tree");
    else if (argv[i] === "--pre-push") setMode("push", valueOf(++i, "--pre-push"));
    else if (argv[i] === "--patterns") opts.patterns = valueOf(++i, "--patterns");
    else if (argv[i] === "--require-patterns") opts.requirePatterns = true;
    else if (argv[i].startsWith("-") || argv[i] === "") throw new UsageError(`unknown option: ${argv[i]}`);
    else setMode("range", argv[i]);
  }
  return opts;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const own = readOwnPatterns(opts.patterns);
  if (own.rules.length === 0) {
    if (opts.requirePatterns) throw new Error("no own patterns found (--require-patterns): expected config/leak_patterns.txt in $ZENO_ROOT or ~/ZenoData");
    console.log("check-leaks: no own patterns file, checking with the generic rules only (fine unless you maintain one).");
  }
  const checker = new Checker(own);

  let checked;
  if (opts.mode === "tree") {
    const files = treeFiles("HEAD");
    checker.files(files);
    checked = `${files.length} files of HEAD`;
  } else {
    let count;
    if (opts.mode === "push") {
      count = checkPush(checker, opts.value);
    } else {
      const commits = listCommits(opts.mode === "range" ? ["--end-of-options", opts.value] : ["HEAD", "--not", "--remotes=origin"]);
      checker.commits(commits);
      count = commits.length;
    }
    checked = `${count} commit${count === 1 ? "" : "s"}`;
  }

  const { findings } = checker;
  if (findings.length === 0) {
    console.log(`check-leaks: ${checked} clean`);
    return 0;
  }
  console.error(`check-leaks: ${findings.length} hit(s) in ${checked}. Matched text is hidden.\n`);
  for (const f of findings.slice(0, MAX_PRINTED)) {
    console.error(`  ${f.where}  ${f.at}\n      ${f.rule}${f.snippet ? `: ${f.snippet}` : ""}`);
  }
  if (findings.length > MAX_PRINTED) console.error(`  … and ${findings.length - MAX_PRINTED} more`);
  if (opts.mode !== "tree") {
    console.error("\nRemoving it in a new commit is not enough, every pushed commit is public: rewrite the commits that have it");
    console.error("(git commit --amend, git rebase -i). See \"Pushing safely\" in CONTRIBUTING.md.");
  }
  return 1;
}

try {
  process.exitCode = main();
} catch (e) {
  // An address with a password in it stays out of the log.
  console.error(`check-leaks: ${e.message.replace(/\/\/[^/\s@]*@/g, "//")}`);
  if (!(e instanceof UsageError)) console.error("check-leaks: could not check, so nothing is approved.");
  process.exitCode = e instanceof UsageError ? 2 : 1;
}
