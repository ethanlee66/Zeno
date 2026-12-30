import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

globalThis.document ??= { documentElement: {} };
globalThis.fetch = async () => new Response("{}");
const { normalizeEnginePref } = await load("src/components/ask/enginePref.ts");
const { brainModelLabel, resolveBrainModel } = await load("src/components/ask/engineDisplay.tsx");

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

const agyProvider = {
  id: "agy",
  label: "Antigravity CLI",
  description: "",
  default_binary: "agy",
  installed: true,
  binary_path: "/usr/local/bin/agy",
  version: "1.0.0",
  models: ["", "gemini-4-neon", "gemini-4-carbon", "gemini-helium", "gemini-4-hydrogen", "gemini-pro-orchestrator", "claude-opus-5-5"],
  efforts: ["", "low", "medium", "high", "xhigh"],
  model_labels: {
    "gemini-4-hydrogen": "Gemini Hydrogen",
    "gemini-helium": "Gemini Helium",
    "gemini-pro-orchestrator": "Orchestrator (Carbon)",
    "claude-opus-5-5": "Claude Opus 5.5",
  },
  model_efforts: {
    "gemini-4-neon": ["low", "medium", "high", "xhigh"],
    "gemini-4-carbon": ["low", "medium", "high"],
    "gemini-helium": ["low", "medium", "high", "xhigh"],
    "gemini-4-hydrogen": ["low", "medium", "high", "xhigh"],
    "gemini-pro-orchestrator": [],
    "claude-opus-5-5": ["low", "medium", "high"],
  },
  supports_mcp_auto: true,
  note: "",
};

test("BrainModelPicker helpers echo legacy suffixed agy configs and dynamic labels/efforts", () => {
  assert.equal(brainModelLabel(agyProvider, "", "CLI default"), "CLI default");
  assert.equal(brainModelLabel(agyProvider, "gemini-helium", "CLI default"), "Gemini Helium");
  assert.equal(brainModelLabel(agyProvider, "gemini-pro-orchestrator", "CLI default"), "Orchestrator (Carbon)");
  assert.equal(brainModelLabel(agyProvider, "claude-opus-5-5", "CLI default"), "Claude Opus 5.5");

  assert.deepEqual(resolveBrainModel(agyProvider, "gemini-4-hydrogen-medium", ""), {
    model: "gemini-4-hydrogen",
    isPreset: true,
    validEfforts: ["low", "medium", "high", "xhigh"],
    effort: "medium",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "gemini-4-hydrogen-medium", "high"), {
    model: "gemini-4-hydrogen",
    isPreset: true,
    validEfforts: ["low", "medium", "high", "xhigh"],
    effort: "high",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "gemini-4-carbon-xhigh", ""), {
    model: "gemini-4-carbon",
    isPreset: true,
    validEfforts: ["low", "medium", "high"],
    effort: "high",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "gemini-4-neon-none", ""), {
    model: "gemini-4-neon",
    isPreset: true,
    validEfforts: ["low", "medium", "high", "xhigh"],
    effort: "",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "gemini-pro-orchestrator", "high"), {
    model: "gemini-pro-orchestrator",
    isPreset: true,
    validEfforts: [],
    effort: "",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "", "high"), {
    model: "",
    isPreset: true,
    validEfforts: ["low", "medium", "high", "xhigh"],
    effort: "high",
  });
  assert.deepEqual(resolveBrainModel(agyProvider, "custom-unknown-id", "medium"), {
    model: "custom-unknown-id",
    isPreset: false,
    validEfforts: ["low", "medium", "high", "xhigh"],
    effort: "medium",
  });
});
