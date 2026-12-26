import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { buildAgentTraceSteps, buildTraceSummaryText, latestPlan, liveActivity, withoutPlanUpdates } = await load("src/components/ask/agentTraceHelpers.ts");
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

const call = (id, name, args, status = "complete") => ({ id, name, status, order: Number(id), summary: "OK", arguments: args });
const RUN = [
  call("1", "update_steps", { steps: STEPS }),
  call("2", "run_command", { CommandLine: "git status" }),
  call("3", "update_steps", { steps: STEPS.map((s, i) => (i < 2 ? { ...s, status: i ? "in_progress" : "done" } : { ...s, title: "Verify all" })) }),
  call("4", "read_file", { Path: "/tmp/a.rs" }),
];

test("several progress updates become one list, the newest, and leave the steps", () => {
  const all = buildAgentTraceSteps(RUN);
  assert.deepEqual(latestPlan(all, true).items.map((i) => [i.title, i.status]), [["Scaffold", "done"], ["Build {db} layer", "active"], ["Verify all", "pending"]]);
  assert.deepEqual(withoutPlanUpdates(all).map((s) => s.id), ["2", "4"]);
});

test("a step still open when the run ended shows as not started", () => {
  assert.deepEqual(latestPlan(buildAgentTraceSteps(RUN), false).items.map((i) => i.status), ["done", "pending", "pending"]);
});

test("a failed or unreadable update stays a step and never replaces the list", () => {
  const all = buildAgentTraceSteps([...RUN, call("5", "update_steps", { steps: [{ title: "Lost", status: "done" }] }, "error"), call("6", "update_steps", { steps: "[{" })]);
  assert.equal(latestPlan(all, true).items.length, 3);
  assert.deepEqual(withoutPlanUpdates(all).map((s) => s.id), ["2", "4", "5", "6"]);
});

test("the live line names the running step, then the answer being written", () => {
  const t = tr().ask.process;
  const line = (calls, hasText) => { const l = liveActivity(withoutPlanUpdates(buildAgentTraceSteps(calls)), hasText); return [l.prefix, l.primary]; };
  const cmd = (status) => call("7", "run_command", { CommandLine: "cargo test" }, status);
  assert.deepEqual(line([...RUN, cmd("running")], true), [t.verbCommandRun, "cargo test"]);
  assert.deepEqual(line([...RUN, cmd("complete")], false), [t.verbCommandDone, "cargo test"]);
  assert.deepEqual(line(RUN, true), [t.composing, ""]);
  assert.deepEqual(line([], false), [t.preparing, ""]);
});

test("progress updates are not counted as actions in the summary", () => {
  const t = tr().ask.process;
  assert.equal(buildTraceSummaryText(withoutPlanUpdates(buildAgentTraceSteps(RUN))).includes(t.summaryActions(2)), false);
});
