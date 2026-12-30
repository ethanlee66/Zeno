// Tests of scripts/check-leaks.mjs and .githooks/pre-push on temporary repositories with made-up patterns.
// Run: node --test scripts/check-leaks.test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { deflateRawSync, gzipSync } from "node:zlib";

const repo = join(dirname(fileURLToPath(import.meta.url)), "..");
const script = join(repo, "scripts/check-leaks.mjs");
const base = mkdtempSync(join(tmpdir(), "zeno-leaks-"));
after(() => rmSync(base, { recursive: true, force: true }));

const SECRET = "Quokka77";
const PATTERNS = "# made-up owner\nQuokka[[:digit:]]+\nacme\\.corp|Ada Marsupial\n";
const ME = "Zeno <zeno@example.com>";
// Put together here so that this file is no hit itself.
const HOME_DIR = ["", "Users", "wombat", "notes"].join("/");
const PRIVATE_KEY = ["-----BEGIN RSA PRIVATE", "KEY-----"].join(" ");

let counter = 0;
function tempDir(name) {
  const dir = join(base, `${++counter}-${name}`);
  mkdirSync(dir, { recursive: true });
  return dir;
}

function run(cmd, args, { cwd, input, env = {} } = {}) {
  // No configuration, patterns or git variables of the machine that runs the tests.
  const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(?:GIT_|ZENO_)/.test(k)));
  const home = join(base, "home");
  mkdirSync(home, { recursive: true });
  const res = spawnSync(cmd, args, {
    cwd, input, encoding: "utf8",
    env: { ...clean, HOME: home, USERPROFILE: home, GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: join(home, "gitconfig"), ...env },
  });
  return { status: res.status, out: `${res.stdout}${res.stderr}` };
}

class Repo {
  constructor({ patterns = PATTERNS } = {}) {
    this.dir = tempDir("repo");
    this.dataRoot = tempDir("data");
    if (patterns !== null) this.patterns(patterns);
    this.git("init", "-q", "-b", "main");
    this.git("config", "user.name", "Zeno");
    this.git("config", "user.email", "zeno@example.com");
    this.commit("feat: first", { "README.md": "hello\n" });
    this.remote = join(tempDir("remote"), "remote.git");
    this.git("init", "-q", "--bare", this.remote);
    this.git("remote", "add", "origin", this.remote);
    this.git("push", "-q", "origin", "main");
  }

  patterns(text) {
    mkdirSync(join(this.dataRoot, "config"), { recursive: true });
    writeFileSync(join(this.dataRoot, "config/leak_patterns.txt"), text);
  }

  git(...args) {
    const res = run("git", args, { cwd: this.dir });
    assert.equal(res.status, 0, `git ${args.join(" ")}\n${res.out}`);
    return res.out.trim();
  }

  write(files) {
    for (const [path, content] of Object.entries(files)) {
      const abs = join(this.dir, path);
      if (content === null) {
        rmSync(abs);
        continue;
      }
      mkdirSync(dirname(abs), { recursive: true });
      writeFileSync(abs, content);
    }
    this.git("add", "-Af", ".");
  }

  commit(message, files = {}, { author = ME } = {}) {
    this.write(files);
    this.git("commit", "-q", "--allow-empty", `--author=${author}`, "-m", message);
    return this.git("rev-parse", "HEAD");
  }

  check(args = [], opts = {}) {
    return run(process.execPath, [script, ...args], { cwd: this.dir, ...opts, env: { ZENO_ROOT: this.dataRoot, ...opts.env } });
  }

  push(args, { cwd = this.dir, env = {} } = {}) {
    return run("git", ["push", ...args], { cwd, env: { ZENO_ROOT: this.dataRoot, PATH: `${dirname(process.execPath)}${delimiter}${process.env.PATH}`, ...env } });
  }

  /** Commits the hook and its script like in the real repository, and enables them. */
  installHook() {
    mkdirSync(join(this.dir, "scripts"));
    mkdirSync(join(this.dir, ".githooks"));
    cpSync(script, join(this.dir, "scripts/check-leaks.mjs"));
    cpSync(join(repo, ".githooks/pre-push"), join(this.dir, ".githooks/pre-push"));
    chmodSync(join(this.dir, ".githooks/pre-push"), 0o755);
    this.commit("chore: hook");
    this.git("push", "-q", "origin", "main");
    this.git("config", "core.hooksPath", ".githooks");
  }

  remoteRefs() {
    return this.git("ls-remote", "origin");
  }
}

function assertHit(res, ...expected) {
  assert.equal(res.status, 1, res.out);
  for (const e of expected) assert.ok(res.out.includes(e), `expected "${e}" in:\n${res.out}`);
  assert.doesNotMatch(res.out, /Quokka|acme|Marsupial|wombat|RSA PRIVATE/, "the matched text must stay hidden");
}

function assertClean(res) {
  assert.equal(res.status, 0, res.out);
}

/** A zip archive with one compressed entry. */
function zip(name, content, { flags = 0 } = {}) {
  const [nameBuf, raw] = [Buffer.from(name), Buffer.from(content)];
  const data = deflateRawSync(raw);
  const local = Buffer.alloc(30);
  local.writeUInt32LE(0x04034b50, 0);
  local.writeUInt16LE(8, 8);
  local.writeUInt32LE(data.length, 18);
  local.writeUInt32LE(raw.length, 22);
  local.writeUInt16LE(nameBuf.length, 26);
  const central = Buffer.alloc(46);
  central.writeUInt32LE(0x02014b50, 0);
  central.writeUInt16LE(flags, 8);
  central.writeUInt16LE(8, 10);
  central.writeUInt32LE(data.length, 20);
  central.writeUInt32LE(raw.length, 24);
  central.writeUInt16LE(nameBuf.length, 28);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(1, 8);
  end.writeUInt16LE(1, 10);
  end.writeUInt32LE(central.length + nameBuf.length, 12);
  end.writeUInt32LE(local.length + nameBuf.length + data.length, 16);
  return Buffer.concat([local, nameBuf, data, central, nameBuf, end]);
}

test("clean commits pass; only commits that are not on origin are checked", () => {
  const r = new Repo();
  r.commit("fix: something", { "a.txt": "text with /Users/you/ and /home/<name>/ placeholders\n" });
  const res = r.check();
  assertClean(res);
  assert.match(res.out, /1 commit clean/);
});

test("content that a later commit removes again is found in the commit that added it", () => {
  const r = new Repo();
  const bad = r.commit("feat: add", { "src/a.txt": `one\ntwo ${SECRET}\n` });
  r.commit("fix: remove", { "src/a.txt": "one\n" });
  const res = r.check();
  assertHit(res, `commit ${bad.slice(0, 10)}`, "src/a.txt:2", "own pattern, line 2");
  assert.match(res.out, /1 hit/);
  assertClean(r.check(["--tree"]));
});

test("a line the file already had is not reported again, a new one is", () => {
  const r = new Repo();
  r.commit("old", { "a.txt": `${SECRET}\n` });
  r.git("push", "-q", "origin", "main");
  r.commit("touch", { "a.txt": `new first line\n${SECRET}\n` });
  assertClean(r.check());
  r.commit("more", { "a.txt": `new first line\n${SECRET}\nx ${SECRET}\n` });
  assertHit(r.check(), "a.txt:3");
  assertHit(r.check(["--tree"]), "a.txt:2", "a.txt:3");
});

test("commit messages, generic rules and paths are checked", () => {
  const r = new Repo();
  r.commit(`fix: for ${SECRET}`);
  assertHit(r.check(), "message:1");
  r.commit("fix", { "a.txt": `${HOME_DIR}\n`, "b.txt": `${PRIVATE_KEY}\n`, [`docs/${SECRET}.txt`]: "x\n" });
  assertHit(r.check(["HEAD~1..HEAD"]), "a.txt:1", "home directory", "b.txt:1", "private key", "path docs/***.txt");
});

test("what a merge itself adds is checked", () => {
  const r = new Repo();
  r.git("checkout", "-q", "-b", "side");
  r.commit("side", { "side.txt": "side\n" });
  r.git("checkout", "-q", "main");
  r.commit("main", { "main.txt": "main\n" });
  r.git("merge", "-q", "--no-commit", "--no-ff", "side");
  const merge = r.commit("Merge branch 'side'", { "side.txt": `side\n${SECRET}\n` });
  assertHit(r.check(), `commit ${merge.slice(0, 10)}`, "side.txt:2");
});

test("only addresses that identify nobody are accepted", () => {
  const login = "12345+quokka77@users.noreply.github.com";
  for (const author of [ME, `quokka <${login}>`, "GitHub <noreply@github.com>"]) {
    const r = new Repo({ patterns: `${PATTERNS}quokka\n` });
    r.commit(`feat: x\n\nCo-Authored-By: Some Tool <noreply@anthropic.com>\nCo-authored-by: quokka <${login}>`, {}, { author });
    assertClean(r.check());
  }
  const r = new Repo();
  r.commit("feat: x", {}, { author: "Zeno <someone@mail.test>" });
  const res = r.check();
  assertHit(res, "author address");
  assert.doesNotMatch(res.out, /someone|mail\.test/);
  assertClean(r.check([], { env: { ZENO_LEAK_ALLOW_EMAILS: "x@y.test, Someone@mail.test" } }));
  r.patterns(`${PATTERNS}allow-email: someone@mail.test\n`);
  assertClean(r.check());

  r.commit("feat: y\n\nCo-authored-by: Someone Else <else@mail.test>");
  assertHit(r.check(), "message:3");
  r.commit("feat: z", {}, { author: `Ada Marsupial <${login}>` });
  assertHit(r.check(["HEAD~1..HEAD"]), "author name");
  r.git("config", "user.email", "someone@else.test");
  r.commit("feat: committer");
  assertHit(r.check(["HEAD~1..HEAD"]), "committer address");
});

test("personal data paths are refused, templates and fixtures are not", () => {
  const denied = [
    "config/domains.json", "config/leak_patterns.txt", "config/projects.yaml", "CLAUDE.local.md", "AGENTS.md", ".agents/x.json",
    "state/zeno.txt", "briefs/a.md", "todos/work.md", "todos/archive/a.md", "memory/SOUL.md", "memory/domains/a/b.md",
    "inbox/work/mail/latest.json", "data/x.sqlite3", "x.db-wal", "web/.env", "key.p12", `backend/src/${"vault"}/a.rs`,
    `backend/src/channels/${"vault"}/a.rs`,
  ];
  const allowed = [
    "config/domains.example.json", "todos/README.md", "memory/SOUL.example.md", "inbox/wechat/README.md", "web/AGENTS.md",
    "templates/root/en/AGENTS.md", "backend/tests/fixtures/sample.db", "backend/tests/fixtures/briefs/a.md",
  ];
  const r = new Repo();
  r.commit("ok", Object.fromEntries(allowed.map((p) => [p, "x\n"])));
  assertClean(r.check());
  r.commit("bad", Object.fromEntries(denied.map((p) => [p, "x\n"])));
  const res = r.check();
  assertHit(res, ...denied.map((p) => `${p}\n`));
  assert.match(res.out, new RegExp(`${denied.length} hit`));
  assertHit(r.check(["--tree"]), ...denied.map((p) => `${p}\n`));
  r.commit("removed again", Object.fromEntries(denied.map((p) => [p, null])));
  assertClean(r.check(["--tree"]));
  assertHit(r.check());
});

test("leftovers of the private repository are refused", () => {
  const r = new Repo();
  r.commit("bad", { "a.rs": `// zeno:${"private"}-begin\n`, "b.md": `run wx${"query3"}\n` });
  assertHit(r.check(), "a.rs:1", "marker of a private block", "b.md:1", "former built-in WeChat reader");
});

test("symlinks to absolute paths are refused, relative ones are not", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  symlinkSync("README.md", join(r.dir, "ok"));
  r.commit("ok");
  assertClean(r.check());
  symlinkSync("/etc/hosts", join(r.dir, "bad"));
  r.commit("bad");
  assertHit(r.check(), "bad", "symlink to an absolute path");
});

test("binary files, UTF-16 text and archives are read", () => {
  const r = new Repo();
  const cases = {
    "a.bin": Buffer.concat([Buffer.from([0, 1, 2, 255]), Buffer.from(`by ${SECRET} `), Buffer.from([0])]),
    "utf16.txt": Buffer.from(`\uFEFFhi ${SECRET}\n`, "utf16le"),
    "plain.zip": zip("in.txt", `${SECRET}\n`),
    "renamed.dat": zip("in.txt", zip("deep.txt", `${SECRET}\n`)),
    "log.gz": gzipSync(`${SECRET}\n`),
    "locked.zip": zip("in.txt", "fine\n", { flags: 1 }),
    "broken.zip": Buffer.from("PK\x03\x04 and nothing else"),
  };
  r.commit("ok", { "ok.zip": zip("in.txt", "fine\n"), "ok.bin": Buffer.from([0, 1, 2, 3]) });
  assertClean(r.check());
  r.commit("bad", cases);
  assertHit(r.check(), ...Object.keys(cases), "cannot be checked (encrypted)", "cannot be checked (no directory)");
});

test("without own patterns: generic rules and a note, or a failure when they are required", () => {
  const r = new Repo({ patterns: null });
  r.commit("x", { "a.txt": `${SECRET}\n` });
  const res = r.check();
  assertClean(res);
  assert.match(res.out, /generic rules only/);
  assert.equal(r.check(["--require-patterns"]).status, 1);
  r.patterns("# only a comment\n\n");
  assert.equal(r.check(["--require-patterns"]).status, 1);
  assert.equal(r.check(["--patterns", join(r.dataRoot, "missing.txt")]).status, 1);
  assertHit(r.check(["--require-patterns"], { env: { ZENO_LEAK_PATTERN: "Quokka7+" } }), "a.txt:1");
});

test("own patterns mean what they mean to grep -E; anything else is an error that does not show the pattern", () => {
  const text = "Quokka\nxQuokka-1]\na.b\naXb\n(q)\ntab\there\na{b\nq77q\nqq\nend.\n";
  const r = new Repo();
  r.commit("x", { "t.txt": text });
  const valid = [
    "^Quokka$", "a\\.b", "a.b", "a[.]b", "[]]", "[^]a-z]Q", "\\(q\\)", "(q|x)7{2}q", "q{2,}", "q7*q", "[[:space:]]here", "a\\{b",
    "[[:upper:]]b", "[[:punct:]]$", "Q[^[:digit:]]+$", "[-1]\\]", "nothing",
  ];
  const hasGrep = run("grep", ["-E", "a"], { input: "a\n" }).status === 0;
  for (const pattern of valid) {
    r.patterns(`${pattern}\n`);
    const lines = [...r.check().out.matchAll(/t\.txt:(\d+)/g)].map((m) => m[1]).join();
    if (hasGrep) {
      const expected = [...run("grep", ["-nE", "-e", pattern], { input: text }).out.matchAll(/^(\d+):/gm)].map((m) => m[1]).join();
      assert.equal(lines, expected, pattern);
    }
  }
  for (const bad of ["Quokka(", "Quokka)", "[Quokka", "Quokka\\b", "Quokka\\d", "Quokka+?", "*Quokka", "Quokka|", "|Quokka", "Quokka||x",
    "(?:Quokka)", "Quokka{x", "[[:quokka:]]", "[Quokka\\]", "Quokka\\", "Q*", "Quokka[z-a]", "()Quokka", "(Quokka)\\1"]) {
    r.patterns(`fine\n${bad}\n`);
    const res = r.check();
    assert.equal(res.status, 1, bad);
    assert.match(res.out, /own pattern, line 2/, bad);
    assert.doesNotMatch(res.out, /Quokka/, bad);
  }
});

test("errors never count as clean", () => {
  const r = new Repo();
  assert.equal(r.check(["nonsense..HEAD"]).status, 1);
  assert.equal(r.check([], { cwd: tempDir("no-repo") }).status, 1);
  assert.equal(r.check([], { env: { PATH: "" } }).status, 1);
  assert.equal(r.check(["--pre-push", r.remote], { input: "garbage\n" }).status, 1);
  assert.equal(r.check(["--pre-push", join(r.dir, "missing")], { input: `r ${r.git("rev-parse", "HEAD")} r ${"0".repeat(40)}\n` }).status, 1);
  assert.equal(r.check(["--unknown"]).status, 2);
  assert.equal(r.check(["--pre-push"]).status, 2);
  assert.equal(r.check(["--tree", "HEAD"]).status, 2);
});

test("hook: a real push is refused or allowed", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  r.installHook();
  const before = r.remoteRefs();

  const good = r.commit("feat: good", { "a.txt": "fine\n" });
  assertClean(r.push(["origin", "main"]));
  assert.ok(r.remoteRefs().includes(good));

  // Added and removed within one push, to the existing and to a new branch.
  r.commit("bad", { "a.txt": `${SECRET}\n` });
  r.commit("good again", { "a.txt": "fine\n" });
  const old = r.remoteRefs();
  assertHit(r.push(["origin", "main"]), "a.txt:1", "Nothing was pushed");
  assertHit(r.push(["origin", "main:refs/heads/new"]), "a.txt:1");
  assert.equal(r.remoteRefs(), old);
  assert.notEqual(old, before);

  // Rewritten: a force push over a commit that is already there works, one that brings something in does not.
  r.git("reset", "-q", "--hard", "HEAD~3");
  r.commit("rewritten", { "b.txt": "fine\n" });
  assertClean(r.push(["--force", "origin", "main"]));
  r.git("commit", "-q", "--amend", "-m", `for ${SECRET}`);
  assertHit(r.push(["--force", "origin", "main"]), "message:1");
  r.git("commit", "-q", "--amend", "-m", "fine");

  // A new branch at a clean commit, its deletion, and a branch name.
  assertClean(r.push(["origin", "main:refs/heads/topic"]));
  assertClean(r.push(["origin", ":refs/heads/topic"]));
  assertHit(r.push(["origin", `main:refs/heads/${SECRET}`]), "ref name");
});

test("hook: tags are checked with their message, tagger and commits", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  r.installHook();
  r.git("tag", "-a", "v1", "-m", "Release 1");
  assertClean(r.push(["origin", "v1"]));
  r.git("tag", "-a", "v2", "-m", `Release for ${SECRET}`);
  assertHit(r.push(["origin", "v2"]), "tag ", "message:1");
  r.git("-c", "user.email=someone@mail.test", "tag", "-a", "v3", "-m", "Release 3");
  assertHit(r.push(["origin", "v3"]), "tagger address");
  r.commit("bad", { "a.txt": `${SECRET}\n` });
  r.git("tag", "v4");
  r.git("reset", "-q", "--hard", "HEAD~1");
  assertHit(r.push(["origin", "v4"]), "a.txt:1");
  assert.doesNotMatch(r.remoteRefs(), /v[234]/);
});

test("hook: what the remote has is asked from the remote, not from stale tracking branches", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  r.installHook();
  // The commits are on the old origin; then origin is pointed at another, public repository.
  r.commit("private", { "a.txt": `${SECRET}\n` });
  r.git("push", "-q", "--no-verify", "origin", "main");
  assertClean(r.push(["origin", "main:refs/heads/copy"]));
  const other = join(tempDir("other"), "public.git");
  r.git("init", "-q", "--bare", other);
  r.git("remote", "set-url", "origin", other);
  assertHit(r.push(["origin", "main"]), "a.txt:1");
  assertHit(r.push([other, "main"]), "a.txt:1");
});

test("hook: works from a linked worktree", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  r.installHook();
  const wt = join(tempDir("wt"), "linked");
  r.git("worktree", "add", "-q", "-b", "topic", wt);
  const commit = (content) => {
    writeFileSync(join(wt, "a.txt"), content);
    r.git("-C", wt, "add", ".");
    r.git("-C", wt, "commit", "-q", "-m", "topic");
  };
  commit("fine\n");
  assertClean(r.push(["origin", "topic"], { cwd: wt }));
  commit(`${SECRET}\n`);
  assertHit(r.push(["origin", "topic"], { cwd: wt }), "a.txt:1");
});

test("hook: zeno.requireLeakPatterns refuses to push without a patterns file", { skip: process.platform === "win32" }, () => {
  const r = new Repo({ patterns: null });
  r.installHook();
  r.commit("fine", { "a.txt": "fine\n" });
  r.git("config", "zeno.requireLeakPatterns", "true");
  const res = r.push(["origin", "main"]);
  assert.equal(res.status, 1, res.out);
  assert.match(res.out, /no own patterns found/);
  r.git("config", "zeno.requireLeakPatterns", "maybe");
  assert.match(r.push(["origin", "main"]).out, /not true or false/);
  r.git("config", "zeno.requireLeakPatterns", "false");
  assertClean(r.push(["origin", "main"]));
});

test("hook: finds node outside PATH and refuses the push without one", { skip: process.platform === "win32" }, () => {
  const r = new Repo();
  r.installHook();
  // A hook without the system-wide places, so that the machine's own node does not count.
  const hook = join(r.dir, ".githooks/pre-push");
  writeFileSync(hook, readFileSync(hook, "utf8").replace(/ \/opt\/homebrew\/bin\/node \/usr\/local\/bin\/node \/usr\/bin\/node/, ""));
  r.commit("chore: test hook");
  const bin = tempDir("bin");
  for (const tool of ["sh", "git", "dirname"]) symlinkSync(run("sh", ["-c", `command -v ${tool}`]).out.trim(), join(bin, tool));
  const home = tempDir("home");
  const exec = () => run(join(bin, "sh"), [hook, "origin", r.remote], {
    cwd: r.dir, env: { PATH: bin, HOME: home, ZENO_ROOT: r.dataRoot }, input: `refs/heads/main ${r.git("rev-parse", "HEAD")} refs/heads/main ${"0".repeat(40)}\n`,
  });
  const res = exec();
  assert.equal(res.status, 1, res.out);
  assert.match(res.out, /Node\.js 18 or newer was not found/);
  const nvm = join(home, ".nvm/versions/node/v99.0.0/bin");
  mkdirSync(nvm, { recursive: true });
  symlinkSync(process.execPath, join(nvm, "node"));
  assert.ok(existsSync(join(nvm, "node")));
  assertClean(exec());
});
