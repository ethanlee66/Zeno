import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { answersOf, splitTurn, waitingCall } = await load("src/components/session/turnParts.ts");
const { buildAgentTraceSteps, liveActivity } = await load("src/components/ask/agentTraceHelpers.ts");
const { tr } = await load("src/i18n/index.tsx");
const { buildTurnGroups } = await load("src/components/sessionDetailHelpers.ts");
const ev = (seq, kind, over = {}) => ({ seq, turn: 1, kind, ts: `t${seq}`, ...over });
const split = (events, messages = []) => {
  const { before, last } = splitTurn(buildTurnGroups(events, true)[0].items, answersOf(messages));
  const short = (p) => [p.toolCalls.map((c) => c.id), p.text];
  return { before: before.map((p) => [...short(p), p.said, p.at]), last: short(last) };
};

test("a message that joined the turn stands between what came before and after it", () => {
  const events = [
    ev(1, "turn_start", { text: "go" }), ev(2, "text", { text: "Looking" }), ev(3, "tool_start", { step_id: "a", name: "Read" }),
    ev(4, "steer", { text: "by month" }), ev(5, "steer", { text: "and by team" }), ev(6, "tool_start", { step_id: "b", name: "Read" }), ev(7, "tool_done", { step_id: "a", name: "Read" }),
    ev(8, "text", { text: "Done" }),
  ];
  assert.deepEqual(split(events), { before: [[["a"], "Looking", "by month", "t4"], [[], "", "and by team", "t5"]], last: [["b"], "Done"] });
  assert.deepEqual(split(events.slice(0, 3)), { before: [], last: [["a"], "Looking"] });
});

test("a reply that was complete before the message is shown as it is stored", () => {
  const events = [ev(1, "text", { text: "Look" }), ev(2, "text", { text: "ing. All fine." }), ev(3, "steer", { text: "sure?" }), ev(4, "text", { text: "Yes" })];
  const messages = [{ role: "user", text: "go" }, { role: "assistant", text: "All fine." }, { role: "user", text: "sure?", steer: true }, { role: "assistant", text: "Yes" }];
  assert.deepEqual(split(events, messages).before, [[[], "All fine.", "sure?", "t3"]]);
  assert.deepEqual(answersOf([{ role: "user", text: "go" }, { role: "assistant", text: "x" }]), []);
});

test("a session that waits for the owner says so in its live line, with a link that can be opened", () => {
  const live = (link, before = []) => {
    const { prefix, kind, link: open } = liveActivity(buildAgentTraceSteps([...before, waitingCall({ state: "running", waiting_for_owner: true, link })]), true);
    return [prefix, kind, open];
  };
  const label = tr().ask.process.tools.waiting_for_owner;
  const ran = { id: "1", name: "run_command", status: "complete", order: 1, arguments: { CommandLine: "ls" } };
  assert.deepEqual(live("https://app.example.com/t/1", [ran]), [label, "waiting", "https://app.example.com/t/1"]);
  assert.deepEqual(live(undefined), [label, "waiting", undefined]);
  assert.deepEqual(live("javascript:alert(1)"), [label, "waiting", undefined]);
  const answered = { ...waitingCall({ waiting_for_owner: true }), status: "complete" };
  assert.equal(liveActivity(buildAgentTraceSteps([ran, answered]), false).primary, "ls");
  assert.equal(liveActivity(buildAgentTraceSteps([answered]), false).prefix, tr().ask.process.preparing);
  assert.equal(waitingCall({ state: "running" }), undefined);
  assert.equal(waitingCall(null), undefined);
});
