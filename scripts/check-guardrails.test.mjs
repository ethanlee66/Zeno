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

// `upper` uses `lower`, which is fine as long as `lower` does not use `upper`. Both are in the lowest folder.
const UPPER = "pub fn up() { crate::base::lower::down(); }\npub fn other() {}\n";
const DOWN = "pub fn down() {}\n";
let counter = 0;

/** What the check prints for a backend of these files (path under backend/ -> text). */
function check(files) {
  const root = join(base, String(++counter));
  const all = { "src/base/upper.rs": UPPER, "src/base/lower.rs": DOWN, ...files };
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

const passes = (out) => !["backend-folders", "backend-module-cycle", "backend-hidden-uses"].some((rule) => failed(out, rule));

test("modules in one direction pass, also when tests use the upper one", () => {
  const out = check({
    "src/base/lower.rs": `${DOWN}#[cfg(test)]\nmod tests {\n    use crate::{self as all, base::upper};\n    fn t() { crate::server::api::run(); }\n}\n`,
    "src/server/api.rs": "use crate::{base::{lower, upper::{self, other}}, server::router};\npub fn run() { lower::down(); super::router::go(); }\n",
    "src/server/router.rs": "pub fn go() {}\n",
  });
  assert.ok(passes(out), out);
});

for (const [name, text] of Object.entries({
  "crate::": "pub fn down() { crate::base::upper::other(); }",
  "a group": "use crate::{\n    base::{\n        third::{a, b},\n        upper::other,\n    },\n};\npub fn down() { other(); }",
  "a group in the folder": "use crate::base::{third, upper::{self, other}};\npub fn down() { other(); }",
  "super::": "pub fn down() { super::upper::other(); }",
  "a super:: group": "use super::{third, upper};\npub fn down() { upper::other(); }",
  "super:: up to the crate root": "pub fn down() { super::super::base::upper::other(); }",
  "super:: from an inline module": "pub mod inner { pub fn down() { super::super::upper::other(); } }",
  "a macro": "macro_rules! m { () => { $crate::base::upper::other() } }",
})) {
  test(`a loop through ${name} fails and names both uses`, () => {
    const out = check({ "src/base/lower.rs": `${text}\n` });
    assert.ok(failed(out, "backend-module-cycle"), out);
    assert.ok(out.includes("[base::lower -> base::upper]") && out.includes("[base::upper -> base::lower]"), out);
  });
}

test("a loop over a third module, from a file in a directory, fails", () => {
  for (const use of ["crate::base::upper", "super::super::upper"]) {
    const out = check({
      "src/base/lower.rs": "pub fn down() { crate::base::third::x(); }\n",
      "src/base/third/mod.rs": "mod deep;\n",
      "src/base/third/deep.rs": `pub fn x() { ${use}::other(); }\n`,
    });
    assert.ok(failed(out, "backend-module-cycle") && out.includes("backend/src/base/third/deep.rs:1"), out);
  }
});

test("a module of the same name in another folder is another module", () => {
  assert.ok(passes(check({ "src/data/lower.rs": "pub fn x() { crate::base::upper::other(); }\n" })));
});

test("a folder that uses a later one fails, the other way round passes", () => {
  const api = { "src/server/api.rs": "pub fn run() { crate::data::todos::x(); }\n", "src/data/todos.rs": "pub fn x() {}\n" };
  assert.ok(passes(check(api)));
  const out = check({ "src/server/api.rs": "pub fn run() {}\n", "src/data/todos.rs": "use crate::{base::lower, server::api};\n" });
  assert.ok(failed(out, "backend-folders") && out.includes("[data::todos -> server::api]"), out);
  assert.ok(!failed(out, "backend-module-cycle"), out);
});

test("a module outside the folders fails", () => {
  for (const path of ["src/stray.rs", "src/stray/mod.rs", "src/stray/deep.rs"]) {
    const out = check({ [path]: DOWN });
    assert.ok(failed(out, "backend-folders") && out.includes(`backend/${path}:1`), out);
  }
  assert.ok(passes(check({ "src/bin/tool.rs": "fn main() { zeno::base::upper::other(); }\n", "src/base/mod.rs": "pub mod lower;\n" })));
});

for (const text of [
  "use crate as c;\npub fn down() { c::base::upper::other(); }",
  "use crate::{self as c};\npub fn down() { c::base::upper::other(); }",
  "use crate::*;\npub fn down() { base::upper::other(); }",
  "use crate::base;\npub fn down() { base::upper::other(); }",
  "use crate::{base as b};\npub fn down() { b::upper::other(); }",
  "use crate::base::{self as b};\npub fn down() { b::upper::other(); }",
  "use crate::base::*;\npub fn down() { upper::other(); }",
  "use super::*;\npub fn down() { upper::other(); }",
  "extern crate self as c;\npub fn down() { c::base::upper::other(); }",
  "pub fn down() { zeno::base::upper::other(); }",
]) {
  test(`a hidden use fails: ${text.split("\n")[0]}`, () => {
    const out = check({ "src/base/lower.rs": `${text}\n` });
    assert.ok(failed(out, "backend-hidden-uses"), out);
  });
}

for (const [name, lines] of Object.entries({
  "re-exports": "pub use upper::other;\n",
  "calls": "pub fn other() { upper::other(); }\n",
})) {
  test(`lib.rs or a folder's mod.rs that ${name} what is in a module fails`, () => {
    for (const list of ["src/lib.rs", "src/base/mod.rs"]) {
      assert.ok(failed(check({ [list]: `pub mod lower;\npub mod upper;\n${lines}` }), "backend-hidden-uses"), list);
    }
  });
}

test("a macro exported to the crate root fails, plain items of lib.rs do not", () => {
  assert.ok(failed(check({ "src/base/upper.rs": `${UPPER}#[macro_export]\nmacro_rules! m { () => {} }\n` }), "backend-hidden-uses"));
  const out = check({ "src/lib.rs": "pub mod base;\nuse std::collections::HashMap;\npub struct Row(HashMap<String, u8>);\n#[cfg(test)]\nmod tests { use super::*; }\n" });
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
  assert.ok(!failed(check({ "src/base/lower.rs": "pub fn down() { platform::set_executable(p); }\n" }), "backend-test-programs"));
});
