import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

globalThis.document ??= { documentElement: {} };
globalThis.fetch = async () => new Response("{}");
const { normalizeEnginePref } = await load("src/components/ask/enginePref.ts");

const model = (id, ...values) => ({ id, label: id, ...(values.length ? { option: { id: "effort", label: "x", values, default: "high" } } : {}) });
const engines = { default: null, catalog: { all_providers: [
  { id: "agy", driver: "agy", label: "Antigravity", runner_id: "agy", models: [
    model("neon", "low", "medium", "high", "xhigh"), model("carbon", "low", "medium", "high"), model("orchestrator"),
  ] },
  { id: "claude", driver: "claude", label: "Claude Code", runner_id: "claude", models: [model("opus", "low", "high")] },
] } };
const effort = (provider, id, value) => normalizeEnginePref({ engine: "local_cli", provider, model: id, effort: value }, engines).effort;

test("a stored agy effort above the model's own is lowered to the highest it has", () => {
  assert.deepEqual(["max", "xhigh", "low", "bogus", ""].map((e) => effort("agy", "neon", e)), ["xhigh", "xhigh", "low", "", ""]);
  assert.deepEqual(["max", "xhigh"].map((e) => effort("agy", "carbon", e)), ["high", "high"]);
  assert.equal(effort("agy", "carbon-xhigh", ""), "high");
  assert.equal(effort("agy", "orchestrator", "max"), "");
});

test("other runners still drop an effort the model does not have", () => {
  assert.deepEqual(["max", "high"].map((e) => effort("claude", "opus", e)), ["", "high"]);
});
