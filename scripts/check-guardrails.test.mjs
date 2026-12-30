// Tests of the backend module rules in scripts/check-guardrails.mjs, on a made-up backend.
// Run: node --test scripts/check-guardrails.test.mjs
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";

const repo = join(dirname(fileURLToPath(import.meta.url)), "..");
const base = mkdtempSync(join(tmpdir(), "zeno-guardrails-"));
after(() => rmSync(base, { recursive: true, force: true }));

// `upper` uses `lower`, which is fine as long as `lower` does not use `upper`.
const UPPER = "pub fn up() { crate::lower::down(); }\npub fn other() {}\n";
let counter = 0;

/** What the check prints for a backend of these files (path under backend/ -> text). */
function check(files) {
  const root = join(base, String(++counter));
  const all = { "src/upper.rs": UPPER, "src/lower.rs": "pub fn down() {}\n", ...files };
  for (const [path, text] of Object.entries(all)) {
    mkdirSync(dirname(join(root, "backend", path)), { recursive: true });
    writeFileSync(join(root, "backend", path), text);
  }
  mkdirSync(join(root, "scripts"));
  cpSync(join(repo, "scripts/check-guardrails.mjs"), join(root, "scripts/check-guardrails.mjs"));
  spawnSync("git", ["init", "-q", root]);
  const res = spawnSync(process.execPath, [join(root, "scripts/check-guardrails.mjs")], { encoding: "utf8" });
  return `${res.stdout}${res.stderr}`;
}

function failed(out, rule) {
  const line = new RegExp(`(PASS|FAIL) +${rule} +\\d`).exec(out);
  assert.ok(line, `no result for ${rule}:\n${out}`);
  return line[1] === "FAIL";
}

test("modules in one direction pass, also when tests use the upper one", () => {
  const out = check({ "src/lower.rs": "pub fn down() {}\n#[cfg(test)]\nmod tests {\n    use crate::{self as all, upper};\n    fn t() { crate::upper::up(); }\n}\n" });
  assert.ok(!failed(out, "backend-module-cycle") && !failed(out, "backend-hidden-uses"), out);
});

for (const [name, text] of Object.entries({
  "crate::": "pub fn down() { crate::upper::other(); }",
  "a group": "use crate::{\n    upper::other,\n};\npub fn down() { other(); }",
  "super::": "pub fn down() { super::upper::other(); }",
  "super:: from an inline module": "pub mod inner { pub fn down() { super::super::upper::other(); } }",
  "a macro": "macro_rules! m { () => { $crate::upper::other() } }",
})) {
  test(`a loop through ${name} fails and names both uses`, () => {
    const out = check({ "src/lower.rs": `${text}\n` });
    assert.ok(failed(out, "backend-module-cycle"), out);
    assert.ok(out.includes("[lower -> upper]") && out.includes("[upper -> lower]"), out);
  });
}

test("a loop over a third module, from a file in a directory, fails", () => {
  const out = check({ "src/lower.rs": "pub fn down() { crate::third::x(); }\n", "src/third/mod.rs": "mod deep;\n", "src/third/deep.rs": "pub fn x() { crate::upper::other(); }\n" });
  assert.ok(failed(out, "backend-module-cycle") && out.includes("backend/src/third/deep.rs:1"), out);
});

for (const text of [
  "use crate as c;\npub fn down() { c::upper::other(); }",
  "use crate::{self as c};\npub fn down() { c::upper::other(); }",
  "use crate::*;\npub fn down() { upper::other(); }",
  "use super::*;\npub fn down() { upper::other(); }",
  "extern crate self as c;\npub fn down() { c::upper::other(); }",
  "pub fn down() { zeno::upper::other(); }",
]) {
  test(`a hidden use fails: ${text.split("\n")[0]}`, () => {
    const out = check({ "src/lower.rs": `${text}\n` });
    assert.ok(failed(out, "backend-hidden-uses"), out);
  });
}

for (const [name, lib] of Object.entries({
  "re-exports": "pub mod lower;\npub mod upper;\npub use upper::other;\n",
  "calls": "pub mod lower;\npub mod upper;\npub fn other() { upper::other(); }\n",
})) {
  test(`lib.rs that ${name} what is in a module fails`, () => {
    assert.ok(failed(check({ "src/lib.rs": lib, "src/lower.rs": "pub fn down() { crate::other(); }\n" }), "backend-hidden-uses"));
  });
}

test("a macro exported to the crate root fails, plain items of lib.rs do not", () => {
  assert.ok(failed(check({ "src/upper.rs": `${UPPER}#[macro_export]\nmacro_rules! m { () => {} }\n` }), "backend-hidden-uses"));
  const out = check({ "src/lib.rs": "pub mod lower;\npub mod upper;\nuse std::collections::HashMap;\npub struct Row(HashMap<String, u8>);\n#[cfg(test)]\nmod tests { use super::*; }\n" });
  assert.ok(!failed(out, "backend-hidden-uses"), out);
});

test("fake programs made by hand and endless waits fail in tests only", () => {
  const inTests = (line) => check({ "tests/http.rs": `fn t() {\n    ${line}\n}\n` });
  for (const line of [
    "zeno::platform::set_executable(&stub);",
    "perms.set_mode(0o755);",
    "let s = \"while [ ! -f '{gate}' ]; do sleep 0.05; done\";",
    "let s = \"while :; do sleep 0.1; done\";",
  ]) assert.ok(failed(inTests(line), "backend-test-programs"), line);
  assert.ok(!failed(inTests("write_exec_script(r, \"x.sh\", \"wait_until -e '{gate}'\");"), "backend-test-programs"));
  assert.ok(!failed(check({ "src/lower.rs": "pub fn down() { platform::set_executable(p); }\n" }), "backend-test-programs"));
});
