import assert from "node:assert/strict";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { buildBackend } from "./build-backend.mjs";
import { RELEASE_BINARIES } from "./stage-resources.mjs";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

/** Runs buildBackend with fake commands. `rcargo`: the wrapper's exit code, or null when it is not installed. */
function build({ rcargo, cargo = 0, env = {}, platform = "darwin" }) {
  const calls = [];
  const spawn = (cmd, args, opts) => {
    if (cmd === "rcargo" && args[0] === "--help") return { status: rcargo === null ? null : 0 };
    calls.push({ cmd, args, opts });
    return { status: cmd === "rcargo" ? rcargo : cargo };
  };
  return { status: buildBackend(CODE_DIR, { env, platform, spawn }), calls, cmds: calls.map((c) => c.cmd) };
}

test("compiles remotely and fetches every packaged binary", () => {
  const { status, calls, cmds } = build({ rcargo: 0 });
  assert.equal(status, 0);
  assert.deepEqual(cmds, ["rcargo"]);
  const { args, opts } = calls[0];
  const pulled = args.filter((_, i) => args[i - 1] === "--pull");
  for (const bin of RELEASE_BINARIES) assert.ok(pulled.includes(`backend/target/release/${bin}`), bin);
  assert.ok(args.lastIndexOf("--pull") < args.indexOf("build"), "rcargo's own options come before the cargo subcommand");
  assert.equal(opts.cwd, CODE_DIR);
  assert.equal(opts.env.RCARGO_INCREMENTAL, "0");
});

test("builds here without rcargo, on other systems, or when asked to", () => {
  assert.deepEqual(build({ rcargo: null }).cmds, ["cargo"]);
  assert.deepEqual(build({ rcargo: 0, platform: "linux" }).cmds, ["cargo"]);
  assert.deepEqual(build({ rcargo: 0, env: { ZENO_BUILD_LOCAL: "1" } }).cmds, ["cargo"]);
});

test("a lost connection falls back to this Mac, a compile error does not", () => {
  assert.deepEqual(build({ rcargo: 255 }).cmds, ["rcargo", "cargo"]);
  const failed = build({ rcargo: 101 });
  assert.equal(failed.status, 101);
  assert.deepEqual(failed.cmds, ["rcargo"]);
});

test("the T3 Code runner is built and fetched too, but not packaged", () => {
  assert.ok(!RELEASE_BINARIES.includes("zeno-runner-t3"));
  const remote = build({ rcargo: 0 }).calls[0].args;
  assert.ok(remote.includes("backend/target/release/zeno-runner-t3"));
  for (const args of [remote, build({ rcargo: null }).calls[0].args]) assert.equal(args[args.indexOf("zeno-runner-t3") - 1], "--bin");
});
