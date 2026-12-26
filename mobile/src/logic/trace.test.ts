/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  bareToolName,
  canonicalTool,
  countSteps,
  extractPlan,
  formatStepArgs,
  isPlanTool,
  inOrder,
  latestPlan,
  stepDetail,
  summarizeThought,
  visibleSteps,
  type Step,
} from "./trace.ts";

test("tool names from different runners and MCP prefixes normalize cleanly", () => {
  assert.equal(bareToolName("mcp__zeno__read_file"), "read_file");
  assert.equal(bareToolName("mcp__zeno__zeno_add_todo"), "add_todo");
  assert.equal(canonicalTool("run_command"), "Bash");
  assert.equal(canonicalTool("mcp__zeno__read_file"), "Read");
  assert.equal(canonicalTool("replace_file_content"), "Edit");
  assert.equal(canonicalTool("search_web"), "WebSearch");
  assert.equal(canonicalTool("update_steps"), "Plan");
  assert.equal(canonicalTool("TodoWrite"), "Plan");
  assert.equal(isPlanTool("mcp__default__update_steps"), true);
  assert.equal(isPlanTool("TodoWrite"), true);
  assert.equal(isPlanTool("Bash"), false);
  assert.equal(stepDetail("run_command", { CommandLine: "cargo test\nls" }), "cargo test");
  assert.equal(stepDetail("mcp__zeno__add_todo", { title: "Pay rent" }), "add_todo Pay rent");
});

test("extractPlan parses array and truncated JSON step lists", () => {
  const fromArray = extractPlan("update_steps", {
    steps: [
      { title: "Read code", status: "done" },
      { title: "Patch mobile", status: "in_progress" },
      { title: "Skip old", status: "skipped" },
      { title: "Run tests", status: "pending" },
    ],
  });
  assert.deepEqual(fromArray, {
    items: [
      { title: "Read code", status: "done" },
      { title: "Patch mobile", status: "active" },
      { title: "Skip old", status: "cancelled" },
      { title: "Run tests", status: "pending" },
    ],
    truncated: false,
  });

  const cut = '[{"title":"Step 1","status":"completed"},{"title":"Step 2","status":"in_progress"},{"title":"Cut';
  const recovered = extractPlan("TodoWrite", { todos: cut });
  assert.deepEqual(recovered, {
    items: [
      { title: "Step 1", status: "done" },
      { title: "Step 2", status: "active" },
    ],
    truncated: true,
  });
  assert.equal(extractPlan("Bash", { steps: [{ title: "x", status: "done" }] }), undefined);
});

test("latestPlan and visibleSteps fold successful plan updates while keeping failed ones", () => {
  const p1 = extractPlan("update_steps", { steps: [{ title: "A", status: "in_progress" }] })!;
  const p2 = extractPlan("update_steps", { steps: [{ title: "A", status: "done" }] })!;
  const steps: Step[] = [
    { id: "1", tool: "Plan", detail: "", state: "ok", plan: p1 },
    { id: "2", tool: "Read", detail: "a.ts", state: "ok", durationMs: 2500 },
    { id: "3", tool: "Plan", detail: "", state: "failed", plan: p1 },
    { id: "4", tool: "Plan", detail: "", state: "ok", plan: p2 },
  ];
  assert.deepEqual(latestPlan(steps, true), p2);
  // A refused update changed nothing, and nothing is in hand any more once the turn is over.
  assert.deepEqual(latestPlan(steps.slice(0, 3), true)?.items, [{ title: "A", status: "active" }]);
  assert.deepEqual(latestPlan([...steps, { ...steps[2]!, id: "5" }], false), p2);
  assert.deepEqual(latestPlan(steps.slice(0, 1), false)?.items, [{ title: "A", status: "pending" }]);
  assert.deepEqual(
    visibleSteps(steps, true).map((s) => s.id),
    ["2", "3"],
  );
  const counts = countSteps(visibleSteps(steps, true));
  assert.equal(counts.reads, 1);
  assert.equal(counts.failed, 1);
  assert.equal(counts.totalDurationMs, 2500);
});

test("thought preview cleans markdown and args format omits empties", () => {
  assert.equal(summarizeThought("```\n## **Check** API first\nmore", "fallback"), "Check API first");
  assert.equal(summarizeThought("   \n  ", "fallback"), "fallback");
  assert.deepEqual(formatStepArgs({ command: "ls", empty: "", count: 3, obj: { a: 1 } }), [
    ["command", "ls"],
    ["count", "3"],
    ["obj", '{\n  "a": 1\n}'],
  ]);
});

test("steps count where the console counts them", () => {
  const step = (name: string): Step => ({ id: name, tool: canonicalTool(name), detail: "", state: "ok" });
  const counts = countSteps(["list_dir", "view_file", "webfetch", "read_url_content", "glob", "notebookedit", "zeno_add_todo"].map(step));
  assert.deepEqual([counts.reads, counts.searches, counts.edits, counts.actions], [2, 3, 1, 1]);
});

test("steps stand in the order they happened, a thought before what followed", () => {
  const step = (id: string, order?: number, kind?: "thinking"): Step => ({ id, tool: "", detail: "", state: "ok", order, kind });
  const ids = (steps: Step[]) => inOrder(steps).map((s) => s.id);
  assert.deepEqual(ids([step("a"), step("b"), step("c")]), ["a", "b", "c"]);
  assert.deepEqual(ids([step("read", 2), step("run", 1), step("why", 2, "thinking")]), ["run", "why", "read"]);
});
