import assert from "node:assert/strict";
import { test } from "node:test";
import {
  chatFields,
  choose,
  effortOf,
  modelOf,
  parseEngines,
  parsePref,
  providerOf,
  sessionFields,
  taskFields,
  type Offer,
} from "./engine.ts";

const option = (id: string, ...values: string[]) => ({ id, label: "x", values, default: "high" });
const RAW = {
  default: { engine: "local_cli", provider: "agy", model: "neon", effort: "medium" },
  catalog: {
    all_providers: [
      { id: "agy", driver: "agy", label: "Antigravity", runner_id: "agy", models: [{ id: "neon", label: "Neon", option: option("effort", "low", "medium", "high") }] },
      { id: "claude", driver: "claude", label: "Claude Code", runner_id: "claude", default_option: option("effort", "low", "high"), models: [{ id: "opus", label: "Opus", option: option("effort", "low", "high") }, { id: "haiku" }] },
      { id: "claudeAgent", driver: "claudeAgent", label: "Claude (T3)", runner_id: "external:t3", models: [{ id: "opus" }] },
      { id: "cursor", driver: "cursor", label: "Grok", runner_id: "external:t3", models: [{ id: "grok", option: option("reasoning", "low") }] },
      { id: "empty", driver: "x", runner_id: "external:x", models: [] },
      { label: "broken" },
    ],
  },
};
const engines = parseEngines(RAW)?.chats as Offer;

test("the catalog is read as the console does: one entry per program, and its own model besides the named ones", () => {
  assert.deepEqual(engines.providers.map((p) => [p.key, p.models.map((m) => m.id)]), [
    ["agy::agy", ["neon", ""]],
    ["claude::claude", ["opus", "haiku", ""]],
    ["external:t3::cursor", ["grok"]],
  ]);
  assert.deepEqual(engines.providers.map((p) => p.models.at(-1)?.effort?.id), [undefined, "effort", "reasoning"]);
  assert.equal(engines.standard?.model, "neon");
  for (const bad of [null, {}, { catalog: { all_providers: "x" } }]) assert.equal(parseEngines(bad), null);
});

test("while a plugin does the work, tasks have a list and a default of their own", () => {
  const both = parseEngines(RAW);
  assert.equal(both?.tasks, both?.chats);
  const claude = RAW.catalog.all_providers[2];
  const split = parseEngines({ ...RAW, tasks: { default: { engine: "local_cli", provider: "external:t3", instance: "claudeAgent", model: "opus" }, all_providers: [claude] } });
  assert.deepEqual([split?.chats.standard?.runnerId, split?.tasks.standard?.runnerId], ["agy", "external:t3"]);
  assert.deepEqual(split?.tasks.providers.map((p) => p.key), ["external:t3::claudeAgent"]);
});

test("a stored choice is found in the catalog, with the effort it runs with", () => {
  const grok = parsePref({ engine: "local_cli", provider: "external:t3", instance: "cursor", model: "grok", effort: "" });
  assert.ok(grok && engines.standard);
  assert.equal(providerOf(engines, grok)?.label, "Grok");
  assert.equal(effortOf(engines, engines.standard), "medium");
  assert.equal(effortOf(engines, { ...engines.standard, effort: "gone" }), "high");
  const own = { ...grok, runnerId: "claude", provider: "claude", model: "" };
  assert.deepEqual([effortOf(engines, own), effortOf(engines, { ...own, effort: "low" })], ["", "low"]);
  assert.equal(modelOf(engines, { ...engines.standard, model: "retired" }), null);
  assert.deepEqual([parsePref(null), parsePref({ engine: "local_cli" })], [null, null]);
});

test("agy runs an effort above the model's own at the highest one it has", () => {
  const agy = parseEngines({ catalog: { all_providers: [
    { id: "agy", driver: "agy", runner_id: "agy", models: [{ id: "carbon", option: option("effort", "low", "medium") }, { id: "neon", option: option("effort", "low", "high", "xhigh") }] },
  ] } })?.chats;
  const provider = agy?.providers[0];
  const [carbon, neon] = provider?.models ?? [];
  assert.ok(agy && provider && carbon && neon);
  const max = { ...choose(provider, neon, null), effort: "max" };
  assert.equal(effortOf(agy, max), "xhigh");
  assert.deepEqual([choose(provider, carbon, max).effort, choose(provider, neon, max).effort], ["medium", "xhigh"]);
});

test("a choice is said the way each route understands it", () => {
  const [agy, claude, t3] = engines.providers;
  assert.ok(agy?.models[0] && claude?.models[0] && claude.models[1] && t3?.models[0]);
  const opus = { ...choose(claude, claude.models[0], null), effort: "low" };
  assert.deepEqual(chatFields(opus), { engine: "local_cli", provider: "claude", model: "opus", effort: "low" });
  assert.deepEqual(parsePref(chatFields(opus)), { ...opus, effortId: "" });
  assert.deepEqual(chatFields(choose(t3, t3.models[0], opus)), {
    engine: "local_cli", provider: "external:t3", model: "grok", effort: "low", instance: "cursor",
  });
  assert.deepEqual([chatFields(undefined), chatFields(null)], [{}, { engine: "default" }]);
  assert.deepEqual(taskFields(opus, true), { runner_id: "claude", provider: "claude", model: "opus", model_options: { effort: "low" } });
  assert.deepEqual(sessionFields(choose(claude, claude.models[1], opus)), { provider: "claude", model: "haiku", model_options: {} });
  assert.deepEqual([taskFields(undefined, true), taskFields(null, true), taskFields(null, false)], [{}, { follow_default: true }, {}]);
});
