import assert from "node:assert/strict";
import { test } from "node:test";
import { MAIN, parseTopics } from "./chat.ts";
import { listPaneWidth, paneLayout } from "./model.ts";
import {
  askTabStatus,
  defaultTopicTarget,
  formatTopicTime,
  groupTopics,
  HOME_TABS,
  isAskRoute,
  isAutoOpenStack,
  isSpreadFull,
  splitTopics,
  tabAt,
  tabIndex,
  wideAutoOpenRoute,
} from "./topics.ts";

const localMs = (y: number, m: number, d: number, hh = 12, mm = 0) => new Date(y, m - 1, d, hh, mm).getTime();
const NOW = localMs(2026, 12, 24, 15, 30);

test("three dock tabs map cleanly between names and clamped indices", () => {
  assert.deepEqual(HOME_TABS, ["waiting", "todos", "chat"]);
  assert.deepEqual(HOME_TABS.map(tabIndex), [0, 1, 2]);
  assert.equal(tabAt(-1), "waiting");
  assert.equal(tabAt(0.2), "waiting");
  assert.equal(tabAt(1.4), "todos");
  assert.equal(tabAt(1.6), "chat");
  assert.equal(tabAt(5), "chat");
});

test("splitTopics always provides a main session even when absent or without children", () => {
  const fromNull = splitTopics(null);
  assert.equal(fromNull.main.id, MAIN);
  assert.equal(fromNull.main.isMain, true);
  assert.deepEqual(fromNull.parallels, []);

  const withoutMain = splitTopics(parseTopics([{ id: "s_1", title: "Alpha", updated_at: "2026-12-24T10:00:00Z" }]));
  assert.equal(withoutMain.main.id, MAIN);
  assert.deepEqual(withoutMain.parallels.map((x) => x.id), ["s_1"]);

  const withMain = splitTopics(
    parseTopics([
      { id: "main", is_main: true, running: true, updated_at: "2026-12-24T11:00:00Z" },
      { id: "s_2", title: "Beta", updated_at: "2026-12-24T10:00:00Z" },
    ]),
  );
  assert.equal(withMain.main.running, true);
  assert.deepEqual(withMain.parallels.map((x) => x.id), ["s_2"]);
});

test("groupTopics separates pinned topics first, then buckets the rest by calendar day", () => {
  const items = [
    { id: "p_old", pinned: true, activeAt: localMs(2025, 1, 10, 9, 0) },
    { id: "t_future", activeAt: localMs(2026, 12, 25, 8, 0) },
    { id: "t_today", activeAt: localMs(2026, 12, 24, 9, 5) },
    { id: "t_yest", activeAt: localMs(2026, 12, 23, 23, 50) },
    { id: "t_week", activeAt: localMs(2026, 12, 18, 12, 0) },
    { id: "t_earlier", activeAt: localMs(2026, 12, 17, 12, 0) },
    { id: "t_missing", activeAt: 0 },
  ];
  const grouped = groupTopics(items, NOW);
  assert.deepEqual(
    grouped.map(({ group, items: rows }) => [group, rows.map((r) => r.id)]),
    [
      ["pinned", ["p_old"]],
      ["today", ["t_future", "t_today"]],
      ["yesterday", ["t_yest"]],
      ["week", ["t_week"]],
      ["earlier", ["t_earlier", "t_missing"]],
    ],
  );
  assert.deepEqual(groupTopics([], NOW), []);
});

test("formatTopicTime shows HH:MM for today/yesterday, MM-DD within a year, and YYYY older", () => {
  assert.equal(formatTopicTime(localMs(2026, 12, 24, 9, 5), NOW, "today"), "09:05");
  assert.equal(formatTopicTime(localMs(2026, 12, 23, 21, 7), NOW, "yesterday"), "21:07");
  assert.equal(formatTopicTime(localMs(2026, 12, 23, 21, 7), NOW, "pinned"), "12-23");
  assert.equal(formatTopicTime(localMs(2026, 12, 18, 8, 0), NOW, "week"), "12-18");
  assert.equal(formatTopicTime(localMs(2025, 11, 1, 8, 0), NOW, "earlier"), "2025");
  assert.equal(formatTopicTime(0, NOW, "earlier"), "");
});

test("defaultTopicTarget remembers the last thread or existing child and falls back to main", () => {
  const topics = parseTopics([
    {
      id: "main",
      is_main: true,
      children: [{ id: "c_live", parent_chat: "main", state: "running" }],
    },
  ]);
  assert.deepEqual(defaultTopicTarget(null, topics), { kind: "chat", id: MAIN });
  assert.deepEqual(defaultTopicTarget({ kind: "chat", id: "s_draft" }, topics), { kind: "chat", id: "s_draft" });
  assert.deepEqual(defaultTopicTarget({ kind: "child", id: "c_live" }, topics), { kind: "child", id: "c_live" });
  assert.deepEqual(defaultTopicTarget({ kind: "child", id: "c_gone" }, topics), { kind: "chat", id: MAIN });
  assert.deepEqual(defaultTopicTarget({ kind: "child", id: "c_any" }, null), { kind: "child", id: "c_any" });
  assert.equal(isAskRoute({ kind: "chat", id: "main" }), true);
  assert.equal(isAskRoute({ kind: "child", id: "c_1" }), true);
  assert.equal(isAskRoute({ kind: "todo" }), false);
});

test("askTabStatus summarizes attention, running and unseen counts across topics and children", () => {
  assert.deepEqual(askTabStatus(null), { attention: 0, running: 0, unseen: 0 });
  const topics = parseTopics([
    {
      id: "main",
      running: true,
      children: [
        { id: "c1", parent_chat: "main", state: "needs_owner" },
        { id: "c2", parent_chat: "main", state: "queued" },
        { id: "c3", parent_chat: "main", state: "completed", unseen: true },
        { id: "c4", parent_chat: "main", state: "completed", unseen: false },
      ],
    },
    { id: "s_1", pending_permission: true },
    { id: "s_2", pending_question: true },
  ]);
  assert.deepEqual(askTabStatus(topics), { attention: 3, running: 2, unseen: 1 });
});

test("wideAutoOpenRoute only auto-opens on wide Ask Zeno tab, never on waiting or todos", () => {
  const topics = parseTopics([
    { id: "main", is_main: true, children: [{ id: "c_1", parent_chat: "main", state: "running" }] },
  ]);
  assert.equal(wideAutoOpenRoute(false, "chat", null, topics), null);
  assert.equal(wideAutoOpenRoute(true, "waiting", null, topics), null);
  assert.equal(wideAutoOpenRoute(true, "todos", null, topics), null);
  assert.deepEqual(wideAutoOpenRoute(true, "chat", null, topics), { kind: "chat", id: MAIN });
  assert.deepEqual(wideAutoOpenRoute(true, "chat", { kind: "child", id: "c_1" }, topics), { kind: "child", id: "c_1" });
});

test("isAutoOpenStack and isSpreadFull keep auto-opened split panes from covering the left list", () => {
  assert.equal(isAutoOpenStack(["chat:main"], "chat:main"), true);
  assert.equal(isAutoOpenStack(["chat:main", "child:c1"], "chat:main"), false);
  assert.equal(isAutoOpenStack(["chat:s_1"], "chat:main"), false);
  assert.equal(isAutoOpenStack(["chat:main"], null), false);

  const spreads = { talk: true, todo: true };
  // Auto-opened chat does not inherit persisted spread full-screen state.
  assert.equal(isSpreadFull("talk", spreads, true), false);
  assert.equal(isSpreadFull("todo", spreads, true), false);
  // Once explicitly opened or spread-toggled (autoOpen becomes false), spread applies normally.
  assert.equal(isSpreadFull("talk", spreads, false), true);
  assert.equal(isSpreadFull("todo", spreads, false), true);
  assert.equal(isSpreadFull("talk", { talk: false, todo: true }, false), false);
  assert.equal(isSpreadFull(null, spreads, false), false);
});

test("wide screen lifecycle: waiting/todos stay full width until selected, Ask Zeno auto-splits and expands if dismissed", () => {
  const screenWidth = 749;
  const splitWidth = listPaneWidth(screenWidth);
  const topics = parseTopics([{ id: "main", is_main: true }]);

  // 1. Entering Waiting or To-dos on wide screen does not auto-open and expands the list full width.
  for (const tab of ["waiting", "todos"] as const) {
    const auto = wideAutoOpenRoute(true, tab, null, topics);
    assert.equal(auto, null);
    const full = isSpreadFull(null, { talk: true, todo: true }, false);
    const layout = paneLayout(screenWidth, true, false, full);
    assert.equal(layout.listWidth, screenWidth);
    assert.equal(layout.showDivider, false);
    assert.equal(layout.split, false);
  }

  // 2. Selecting a todo switches to split view; toggling Spread expands the detail; closing returns to full width.
  const openSplit = paneLayout(screenWidth, true, true, isSpreadFull("todo", { talk: false, todo: false }, false));
  assert.equal(openSplit.split, true);
  assert.equal(openSplit.listWidth, splitWidth);
  assert.equal(openSplit.paneWidth, screenWidth - splitWidth);
  assert.equal(openSplit.showDivider, true);

  const openSpread = paneLayout(screenWidth, true, true, isSpreadFull("todo", { talk: false, todo: true }, false));
  assert.equal(openSpread.split, false);
  assert.equal(openSpread.paneWidth, screenWidth);
  assert.equal(openSpread.paneEdge, 0);
  assert.equal(openSpread.showDivider, false);

  const afterClose = paneLayout(screenWidth, true, false, false);
  assert.equal(afterClose.listWidth, screenWidth);
  assert.equal(afterClose.showDivider, false);

  // 3. Ask Zeno auto-opens in split view (even with persisted Spread), and expands to full width if manually closed.
  const askAuto = wideAutoOpenRoute(true, "chat", null, topics);
  assert.deepEqual(askAuto, { kind: "chat", id: MAIN });
  const askAutoOpen = isAutoOpenStack(["chat:main"], "chat:main");
  const askSplit = paneLayout(screenWidth, true, true, isSpreadFull("talk", { talk: true, todo: false }, askAutoOpen));
  assert.equal(askSplit.split, true);
  assert.equal(askSplit.listWidth, splitWidth);
  assert.equal(askSplit.showDivider, true);

  const askDismissed = paneLayout(screenWidth, true, false, false);
  assert.equal(askDismissed.listWidth, screenWidth);
  assert.equal(askDismissed.showDivider, false);
});
