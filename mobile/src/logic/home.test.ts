import assert from "node:assert/strict";
import { test } from "node:test";
import { parseTopics } from "./chat.ts";
import {
  defaultHomeTarget,
  failureKey,
  failureStamp,
  historyOf,
  homeKey,
  homeView,
  RECENT_LIMIT,
  type HomeData,
} from "./home.ts";
import { finishedCards, parseCard, parsePermissions, type Card, type Json, type Snapshot } from "./model.ts";
import { handoffStamp, parseTodoData, type TodoData } from "./todos.ts";

const NOW = Date.parse("2026-12-24T12:00:00Z");
const at = (hour: number, day = 24) => `2026-12-${day}T${String(hour).padStart(2, "0")}:00:00Z`;

const card = (id: string, over: Json = {}): Card =>
  parseCard({ id, domain: "work", status: "executed", created_at: at(1, 20), payload: { title: id }, ...over })!;
const ended = (id: string, finished: string, over: Json = {}, status = "completed"): Card =>
  card(id, { receipt: { session_id: "s", session_status: status, finished_at: finished }, ...over });
const plan = (id: string, over: Json = {}): Card =>
  card(id, { receipt: { session_id: "s", session_status: "completed", design_phase: "design_ready" }, ...over });
/** To-dos of the workspace `work`; each value is the task on it. */
function todosOf(links: Record<string, Json | null>, over: Record<string, Json> = {}): TodoData {
  const work = Object.keys(links).map((id, line) => ({ id, line, text: id, section_key: "triage", ...over[id] }));
  const workbenches = Object.fromEntries(Object.entries(links).filter(([, link]) => link));
  return parseTodoData({ todos: { work }, todo_workbenches: { work: workbenches } })!;
}
const done = (task: string, finished: string, status = "completed"): Json => ({
  proposal_id: task,
  proposal_status: "executed",
  session_status: status,
  finished_at: finished,
});
const home = (inbox: Partial<Snapshot>, over: Partial<HomeData> = {}): HomeData => ({
  inbox: { cards: [], permissions: [], workspaces: [], logo: null, startedAt: 0, ...inbox },
  todos: null,
  dismissed: {},
  ...over,
});
const handed = (d: HomeData, now = NOW) => homeView(d, now).handoffs.map((h) => `${h.key}${h.failed ? "!" : ""}`);

test("handed over to-dos and failed tasks without one wait, newest first, and are not repeated below", () => {
  const cards = [
    ended("p_a", at(9), { todo_id: "a" }),
    ended("p_a_before", at(3), { todo_id: "a" }, "failed"),
    ended("p_b", at(11), { todo_id: "b" }, "failed"),
    ended("lone_failed", at(10), {}, "failed"),
    ended("lone_done", at(8)),
    ended("p_closed", at(7), { todo_id: "closed" }),
  ];
  const todos = todosOf(
    { a: done("p_a", at(9)), b: done("p_b", at(11), "failed"), closed: done("p_closed", at(7)), untouched: null },
    { closed: { done: true } },
  );
  const d = home({ cards }, { todos });
  assert.deepEqual(handed(d), ["work:b!", ":lone_failed!", "work:a"]);
  const view = homeView(d, NOW);
  assert.deepEqual(view.recent.map((c) => c.id), ["lone_done", "p_closed"]);
  assert.deepEqual([view.waiting, view.hasHistory], [3, true]);
  // Before the to-dos are loaded their tasks are only in the list of what ended.
  assert.deepEqual(handed(home({ cards })), [":lone_failed!"]);
});

test("a to-do whose plan waits, or whose task runs again, is listed once", () => {
  const cards = [plan("p_plan", { todo_id: "a" }), card("p_run", { todo_id: "b", session_active: true })];
  const view = homeView(home({ cards }, { todos: todosOf({ a: done("p_plan", at(9)), b: done("p_run", at(8)) }) }), NOW);
  assert.deepEqual([view.decisions.map((i) => i.id), view.handoffs, view.running.map((c) => c.id), view.waiting], [["p_plan"], [], ["p_run"], 1]);
});

test("what was put aside no longer waits until it ends again", () => {
  const failed = ended("lone", at(10), {}, "failed");
  const todos = todosOf({ a: done("p_a", at(9)) });
  const dismissed = { [failureKey(failed)]: failureStamp(failed), "work:a": handoffStamp(todos.links["work:a"]!) };
  const d = home({ cards: [failed, ended("p_a", at(9), { todo_id: "a" })] }, { todos, dismissed });
  assert.deepEqual(handed(d), []);
  assert.deepEqual(homeView(d, NOW).recent.map((c) => c.id), ["lone", "p_a"]);
  assert.deepEqual(handed(home({ cards: [ended("lone", at(11), {}, "failed")] }, { dismissed })), [":lone!"]);
});

test("an old failure is history", () => {
  const d = home({ cards: [ended("lone", at(12, 18), {}, "failed")] });
  assert.deepEqual(handed(d), [":lone!"]);
  assert.deepEqual(handed(d, NOW + 86_400_000), []);
});

test("only the newest few that ended are listed", () => {
  const cards = [1, 4, 2, 5, 3].map((hour) => ended(`t${hour}`, at(hour)));
  assert.deepEqual(homeView(home({ cards }), NOW).recent.map((c) => c.id), ["t5", "t4", "t3"]);
  assert.equal(RECENT_LIMIT, 3);
});

test("the list counts as changed when something enters, leaves or starts, not when it is only refreshed", () => {
  const todos = todosOf({ a: done("p_a", at(9)) });
  const base = home({ cards: [plan("a"), plan("b")] }, { todos });
  const key = homeKey(base, NOW);
  const same = home({ cards: [{ ...plan("a"), title: "neu" }, plan("b")], startedAt: 9 }, { todos });
  assert.equal(homeKey(same, NOW), key);
  const changed: HomeData[] = [
    home({ cards: [plan("a")] }, { todos }),
    home({ cards: [plan("a", { status: "executing" }), plan("b")] }, { todos }),
    home({ cards: [plan("a"), plan("b"), ended("c", at(9))] }, { todos }),
    home({ cards: [plan("a"), plan("b")], topics: parseTopics([{ id: "main", running: true }]) }, { todos }),
    home({ cards: [plan("a"), plan("b")] }),
  ];
  for (const d of changed) assert.notEqual(homeKey(d, NOW), key);
});

test("beside the list opens what is most urgent: approvals, plans, choices, handed over, running, ended", () => {
  const cards = [ended("done", at(10))];
  const target = (inbox: Partial<Snapshot>, over: Partial<HomeData> = {}) => defaultHomeTarget(home(inbox, over), NOW);
  const [choice] = parseTopics([{ id: "s_choice", updated_at: at(11), pending_question: true }]);
  const [replying] = parseTopics([{ id: "main", updated_at: at(10), running: true }]);
  const run = card("run", { session_active: true });
  const todos = todosOf({ a: done("p_a", at(9)) });
  const permissions = parsePermissions([{ request_id: "perm", session_id: "s_perm", expires_in_seconds: 60 }], NOW);
  assert.equal(target({}), null);
  assert.deepEqual(target({ cards }), { kind: "card", id: "done" });
  assert.deepEqual(target({ cards, topics: [replying!] }), { kind: "chat", id: "main" });
  assert.deepEqual(target({ cards: [...cards, run], topics: [replying!] }), { kind: "card", id: "run" });
  assert.deepEqual(target({ cards: [...cards, run] }, { todos }), { kind: "todo", id: "a", domain: "work" });
  assert.deepEqual(target({ cards, topics: [choice!, replying!] }, { todos }), { kind: "chat", id: "s_choice" });
  assert.deepEqual(target({ cards: [...cards, plan("plan")], topics: [choice!] }, { todos }), { kind: "card", id: "plan" });
  assert.deepEqual(target({ cards: [plan("plan")], permissions, topics: [choice!] }, { todos }), { kind: "permission", id: "perm" });
});

test("each count in the history says what its filter would show", () => {
  const cards = finishedCards(
    home({
      cards: [
        ended("w_done", at(9), { todo_id: "a" }),
        ended("w_failed", at(8), {}, "failed"),
        ended("h_done", at(7), { domain: "home" }),
        ended("h_stopped", at(6), { domain: "home", todo_id: "b" }, "cancelled"),
      ],
    }).inbox,
  );
  const ids = (h: { shown: Card[] }) => h.shown.map((c) => c.id);
  const everything = historyOf(cards, { status: "all", domain: null, standalone: false });
  assert.deepEqual([ids(everything).length, everything.counts, everything.standalone], [4, { all: 4, completed: 2, failed: 1, cancelled: 1 }, 2]);
  const atHome = historyOf(cards, { status: "completed", domain: "home", standalone: false });
  assert.deepEqual([ids(atHome), atHome.counts, atHome.standalone], [["h_done"], { all: 2, completed: 1, failed: 0, cancelled: 1 }, 1]);
  const alone = historyOf(cards, { status: "all", domain: "home", standalone: true });
  assert.deepEqual([ids(alone), alone.counts, alone.standalone], [["h_done"], { all: 1, completed: 1, failed: 0, cancelled: 0 }, 1]);
});
