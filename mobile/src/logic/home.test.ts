import assert from "node:assert/strict";
import { test } from "node:test";
import { parseTopics } from "./chat.ts";
import {
  cardPinKey,
  chatPinKey,
  defaultHomeTarget,
  failureKey,
  failureStamp,
  historyOf,
  homeKey,
  homeView,
  permissionPinKey,
  SETTLED_PREVIEW_LIMIT,
  todoPinKey,
  type HomeData,
} from "./home.ts";
import { finishedCards, parseCard, parsePermissions, type Card, type Json, type Snapshot } from "./model.ts";
import { handoffStamp, parseTodoData, type TodoData } from "./todos.ts";

const NOW = Date.parse("2026-12-24T12:00:00Z");
const at = (hour: number, day = 24) => `2026-12-${String(day).padStart(2, "0")}T${String(hour).padStart(2, "0")}:00:00Z`;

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

test("active keeps urgent permissions first by deadline and mixes plans, choices and handoffs by return time desc", () => {
  const permissions = parsePermissions(
    [
      { request_id: "perm_slow", session_id: "s_p2", expires_in_seconds: 120 },
      { request_id: "perm_fast", session_id: "s_p1", expires_in_seconds: 25 },
      { request_id: "perm_expired", session_id: "s_p3", expires_in_seconds: 0 },
    ],
    NOW,
  );
  const topics = parseTopics([
    { id: "chat_choice", updated_at: at(10), pending_question: true },
  ]);
  const cards = [
    plan("p_plan", { updated_at: at(11) }),
    ended("p_a", at(9), { todo_id: "a" }),
    ended("p_a_before", at(3), { todo_id: "a" }, "failed"),
    ended("p_b", at(12), { todo_id: "b" }, "failed"),
    ended("lone_failed", at(10, 24), {}, "failed"),
    ended("lone_done", at(8)),
    ended("p_closed", at(7), { todo_id: "closed" }),
  ];
  const todos = todosOf(
    { a: done("p_a", at(9)), b: done("p_b", at(12), "failed"), closed: done("p_closed", at(7)), untouched: null },
    { closed: { done: true } },
  );
  const view = homeView(home({ cards, permissions, topics }, { todos }), NOW);
  assert.deepEqual(
    view.active.map((i) => `${i.kind}:${i.key}`),
    [
      "permission:permission:perm_fast",
      "permission:permission:perm_slow",
      "handoff:todo:work:b",
      "plan:card:p_plan",
      "handoff:card:lone_failed",
      "choice:chat:chat_choice",
      "handoff:todo:work:a",
    ],
  );
  assert.deepEqual(
    view.settled.map((s) => s.key),
    ["card:lone_done", "card:p_closed"],
  );
  assert.deepEqual([view.waiting, view.hasHistory], [7, true]);
});

test("a to-do whose plan waits, or whose task runs again, is listed once", () => {
  const cards = [plan("p_plan", { todo_id: "a" }), card("p_run", { todo_id: "b", session_active: true })];
  const view = homeView(home({ cards }, { todos: todosOf({ a: done("p_plan", at(9)), b: done("p_run", at(8)) }) }), NOW);
  assert.deepEqual(
    [view.active.map((i) => i.key), view.working.map((i) => i.key), view.waiting],
    [["card:p_plan"], ["card:p_run"], 1],
  );
});

test("working mixes running chat topics and running task cards newest active first", () => {
  const topics = parseTopics([
    { id: "chat_old", updated_at: at(8), running: true },
    { id: "chat_new", updated_at: at(11), running: true },
  ]);
  const cards = [
    card("task_mid", { session_active: true, updated_at: at(10) }),
    card("task_oldest", { status: "executing", created_at: at(7) }),
  ];
  const view = homeView(home({ cards, topics }), NOW);
  assert.deepEqual(
    view.working.map((w) => `${w.kind}:${w.key}`),
    [
      "workingChat:chat:chat_new",
      "workingCard:card:task_mid",
      "workingChat:chat:chat_old",
      "workingCard:card:task_oldest",
    ],
  );
});

test("snoozed lists snoozed open to-dos by wake time asc and drops expired or closed ones", () => {
  const todos = todosOf(
    { later: null, soon: null, expired: null, no_time: null, closed_snoozed: null },
    {
      later: { snooze: "2026-12-26T09:00:00Z", snoozed: true },
      soon: { snooze: "2026-12-25T08:00:00Z", snoozed: true },
      expired: { snooze: "2026-12-24T10:00:00Z", snoozed: true },
      no_time: { snoozed: true },
      closed_snoozed: { done: true, snooze: "2026-12-25T07:00:00Z", snoozed: true },
    },
  );
  const view = homeView(home({}, { todos }), NOW);
  assert.deepEqual(
    view.snoozed.map((s) => s.key),
    ["todo:work:soon", "todo:work:later", "todo:work:no_time"],
  );
});

test("dismissed handoffs and old lone failures move into settled sorted by finish time desc", () => {
  const failed = ended("lone", at(10), {}, "failed");
  const oldFailed = ended("old_lone", at(12, 16), {}, "failed");
  const todos = todosOf({
    a: done("p_a", at(9)),
    orphan: done("p_missing", at(11), "failed"),
  });
  const dismissed = {
    [failureKey(failed)]: failureStamp(failed),
    "work:a": handoffStamp(todos.links["work:a"]!),
    "work:orphan": handoffStamp(todos.links["work:orphan"]!),
  };
  const d = home({ cards: [failed, oldFailed, ended("p_a", at(9), { todo_id: "a" })] }, { todos, dismissed });
  const view = homeView(d, NOW);
  assert.deepEqual(view.active, []);
  assert.equal(view.waiting, 0);
  assert.deepEqual(
    view.settled.map((s) => [s.kind, s.key, s.dismissed]),
    [
      ["todo", "todo:work:orphan", true],
      ["card", "card:lone", true],
      ["card", "card:p_a", true],
      ["card", "card:old_lone", false],
    ],
  );
  // A newer failure of the same lone task returns to active.
  const again = homeView(home({ cards: [ended("lone", at(11), {}, "failed")] }, { dismissed }), NOW);
  assert.deepEqual(again.active.map((i) => i.key), ["card:lone"]);
});

test("settled keeps preview count capped while preserving total count and history flag", () => {
  const cards = Array.from({ length: SETTLED_PREVIEW_LIMIT + 4 }, (_, i) =>
    ended(`t${i + 1}`, at(1 + i, 10)),
  );
  const view = homeView(home({ cards }), NOW);
  assert.equal(view.settled.length, SETTLED_PREVIEW_LIMIT);
  assert.equal(view.settledTotal, SETTLED_PREVIEW_LIMIT + 4);
  assert.equal(view.hasHistory, true);
  assert.equal(view.settled[0]?.key, `card:t${SETTLED_PREVIEW_LIMIT + 4}`);
});

test("local pins move active and working items to pinned without changing waiting count, and yield to snoozed/settled", () => {
  const permissions = parsePermissions(
    [{ request_id: "perm1", session_id: "s_p", expires_in_seconds: 60 }],
    NOW,
  );
  const topics = parseTopics([{ id: "main", updated_at: at(10), running: true }]);
  const cards = [
    plan("p_plan", { updated_at: at(9) }),
    ended("p_handoff", at(8), { todo_id: "a" }),
    ended("p_done", at(7)),
  ];
  const todos = todosOf(
    { a: done("p_handoff", at(8)), snoozed_todo: null },
    { snoozed_todo: { snooze: "2026-12-26T09:00:00Z", snoozed: true } },
  );
  const pinned = {
    [permissionPinKey("perm1")]: 9000, // permissions are never moved to pinned
    [chatPinKey("main")]: 5000, // working item pinned
    [cardPinKey("p_handoff")]: 4000, // alias matches todo:work:a handoff
    [cardPinKey("p_done")]: 8000, // settled items stay in settled
    [todoPinKey({ domain: "work", id: "snoozed_todo" })]: 7000, // snoozed items stay in snoozed
  };
  const view = homeView(home({ cards, permissions, topics }, { todos, pinned }), NOW);
  assert.deepEqual(
    view.pinned.map((i) => `${i.kind}:${i.key}`),
    ["workingChat:chat:main", "handoff:todo:work:a"],
  );
  assert.deepEqual(
    view.active.map((i) => `${i.kind}:${i.key}`),
    ["permission:permission:perm1", "plan:card:p_plan"],
  );
  assert.deepEqual(view.working, []);
  assert.deepEqual(view.snoozed.map((s) => s.key), ["todo:work:snoozed_todo"]);
  assert.deepEqual(view.settled.map((s) => s.key), ["card:p_done"]);
  // waiting counts perm1 + p_plan + todo:work:a (3), NOT the pinned working chat.
  assert.equal(view.waiting, 3);
});

test("homeKey changes when sections, order or pins change, not on cosmetic refreshes", () => {
  const todos = todosOf(
    { a: done("p_a", at(9)), s: null },
    { s: { snooze: "2026-12-25T09:00:00Z", snoozed: true } },
  );
  const base = home({ cards: [plan("a", { updated_at: at(10) }), plan("b", { updated_at: at(8) })] }, { todos });
  const key = homeKey(base, NOW);
  const same = home(
    { cards: [{ ...plan("a", { updated_at: at(10) }), title: "neu" }, plan("b", { updated_at: at(8) })], startedAt: 9 },
    { todos },
  );
  assert.equal(homeKey(same, NOW), key);

  const changed: HomeData[] = [
    home({ cards: [plan("a", { updated_at: at(10) })] }, { todos }),
    home({ cards: [plan("a", { updated_at: at(10) }), plan("b", { updated_at: at(8) })] }, { todos, pinned: { "card:b": 100 } }),
    home({ cards: [plan("a", { status: "executing" }), plan("b", { updated_at: at(8) })] }, { todos }),
    home({ cards: [plan("a", { updated_at: at(10) }), plan("b", { updated_at: at(8) }), ended("c", at(9))] }, { todos }),
    home({ cards: [plan("a", { updated_at: at(10) }), plan("b", { updated_at: at(8) })], topics: parseTopics([{ id: "main", running: true }]) }, { todos }),
    home({ cards: [plan("a", { updated_at: at(10) }), plan("b", { updated_at: at(8) })] }),
  ];
  for (const d of changed) assert.notEqual(homeKey(d, NOW), key);
});

test("defaultHomeTarget prioritizes urgent permission, then pinned, active, working, snoozed, settled", () => {
  const cards = [ended("done", at(10))];
  const target = (inbox: Partial<Snapshot>, over: Partial<HomeData> = {}) => defaultHomeTarget(home(inbox, over), NOW);
  const [choice] = parseTopics([{ id: "s_choice", updated_at: at(11), pending_question: true }]);
  const [replying] = parseTopics([{ id: "main", updated_at: at(10), running: true }]);
  const run = card("run", { session_active: true, updated_at: at(11) });
  const snoozedTodos = todosOf({ later: null }, { later: { snooze: "2026-12-25T09:00:00Z", snoozed: true } });
  const todos = todosOf({ a: done("p_a", at(9)) });
  const permissions = parsePermissions([{ request_id: "perm", session_id: "s_perm", expires_in_seconds: 60 }], NOW);

  assert.equal(target({}), null);
  assert.deepEqual(target({ cards }), { kind: "card", id: "done" });
  assert.deepEqual(target({ cards }, { todos: snoozedTodos }), { kind: "todo", id: "later", domain: "work" });
  assert.deepEqual(target({ cards, topics: [replying!] }, { todos: snoozedTodos }), { kind: "chat", id: "main" });
  assert.deepEqual(target({ cards: [...cards, run], topics: [replying!] }), { kind: "card", id: "run" });
  assert.deepEqual(target({ cards: [...cards, run] }, { todos }), { kind: "todo", id: "a", domain: "work" });
  assert.deepEqual(target({ cards, topics: [choice!, replying!] }, { todos }), { kind: "chat", id: "s_choice" });
  assert.deepEqual(
    target({ cards, topics: [choice!, replying!] }, { todos, pinned: { "chat:main": 1000 } }),
    { kind: "chat", id: "main" },
  );
  assert.deepEqual(
    target({ cards: [plan("plan")], permissions, topics: [choice!, replying!] }, { todos, pinned: { "chat:main": 1000 } }),
    { kind: "permission", id: "perm" },
  );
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
