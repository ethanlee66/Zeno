import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { buildAgentTraceSteps } = await load("src/components/ask/agentTraceHelpers.ts");
const { tr } = await load("src/i18n/index.tsx");

const LABEL = tr().ask.process.tools.update_steps;
const STEPS = [
  { status: "done", title: "Scaffold" },
  { status: "in_progress", title: "Build {db} layer" },
  { status: "pending", title: "Verify" },
];
const step = (args, name = "update_steps") =>
  buildAgentTraceSteps([{ id: "1", name, status: "complete", summary: "OK", arguments: args }])[0];

test("a step list sent as JSON text becomes a checklist", () => {
  const s = step({ steps: JSON.stringify(STEPS) });
  assert.deepEqual(s.plan, {
    items: [
      { title: "Scaffold", status: "done" },
      { title: "Build {db} layer", status: "active" },
      { title: "Verify", status: "pending" },
    ],
    truncated: false,
  });
  assert.deepEqual([s.prefix, s.primary, s.toolArgs], [`${LABEL} 1/3`, "Build {db} layer", []]);
});

test("Claude's TodoWrite list reads the same way", () => {
  const s = step({ todos: [{ content: "A", status: "completed", activeForm: "Doing A" }] }, "TodoWrite");
  assert.deepEqual(s.plan.items, [{ title: "A", status: "done" }]);
  assert.deepEqual([s.prefix, s.primary], [`${LABEL} 1/1`, ""]);
});

test("a cut list keeps its complete steps and shows no count", () => {
  const raw = JSON.stringify(STEPS);
  const s = step({ steps: `${raw.slice(0, raw.indexOf("Verify") + 2)}…` });
  assert.deepEqual(s.plan.items.map((i) => i.title), ["Scaffold", "Build {db} layer"]);
  assert.equal(s.plan.truncated, true);
  assert.equal(s.prefix, LABEL);
});

test("an unreadable list falls back to the raw argument", () => {
  const s = step({ steps: "[{\"sta…" });
  assert.equal(s.plan, undefined);
  assert.equal(s.toolArgs.length, 1);
});
