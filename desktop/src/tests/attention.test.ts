import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { buildAttention, parseDesktopAction, plainTitle, type Attention, type AttentionSource } from "../main/attention";
import { AttentionWatcher } from "../main/attentionWatcher";
import { buildTrayTemplate, menuKey, opensPanel, trayBadge, trayTooltip, type TrayMenuHandlers, type TrayState } from "../main/tray";

const NOW = new Date(2026, 11, 26, 12, 0);
const ago = (min: number) => new Date(NOW.getTime() - min * 60_000).toISOString();
const todo = (id: string, extra: object = {}) =>
  ({ id, domain: "work", done: false, rejected: false, text: `**${id}**`, due: null, due_has_time: false, overdue: false, snooze: null, snoozed: false, ...extra });
const chat = (id: string, extra: object = {}) => ({ id, title: id, updated_at: ago(5), running: false, pending_permission: false, ...extra });
const topic = (id: string, state: string, extra: object = {}) =>
  ({ id, kind: "session" as const, title: id, domain: "work", todo_id: null, state, unseen: false, updated_at: ago(3), ...extra });
const source = (over: Partial<{ todos: object[]; workbenches: object; sessions: object[]; alerts: object[] }> = {}) => ({
  overview: { todos: { work: over.todos ?? [] }, todo_workbenches: { work: over.workbenches ?? {} } },
  chats: { sessions: over.sessions ?? [] }, status: { health: { alerts: over.alerts ?? [] } },
}) as AttentionSource;
const names = (rows: Array<{ title: string; kind?: string }>) => rows.map((r) => (r.kind ? `${r.kind}:${r.title}` : r.title));

describe("tray attention", () => {
  it("puts what needs an answer before finished work, newest first", () => {
    const done = (min: number) => ({ proposal_id: "p", session_status: "completed", finished_at: ago(min) });
    const got = buildAttention(source({
      todos: [todo("old"), todo("new"), todo("planned")],
      workbenches: { old: done(90), new: done(1), planned: done(2) },
      sessions: [
        chat("allow", { running: true, pending_permission: true }), chat("ask", { pending_question: true }), chat("busy", { running: true, pending_question: true }),
        chat("ask-old", { pending_question: true, updated_at: ago(4 * 1440) }),
        chat("main", { children: [
          topic("plan", "needs_owner"), topic("seen", "completed"), topic("result", "completed", { unseen: true }), topic("broken", "failed", { unseen: true }), topic("queued", "queued"),
          topic("c-todo", "needs_owner", { kind: "todo", todo_id: "planned" }), topic("c-todo2", "completed", { kind: "todo", todo_id: "new", unseen: true }),
        ] }),
      ],
    }), {}, NOW);
    assert.deepEqual(names(got.waiting), ["plan:planned", "plan:plan", "permission:allow", "question:ask", "finished:new", "finished:result", "failed:broken", "finished:old"]);
    assert.deepEqual(names(got.running), ["busy", "queued"]);
    assert.deepEqual(got.waiting[0].action, { open: "todo", domain: "work", id: "planned" });
    assert.deepEqual(got.waiting[1].action, { open: "topic", id: "plan" });
  });

  it("lists only errors as alerts, by their first clause, with the page that fixes them", () => {
    const got = buildAttention(source({ alerts: [
      { key: "source:mail", kind: "auth", level: "error", message: "数据源 mail 认证失败，需要你处理：HTTP 401。" },
      { key: "brain_failing", kind: "brain", level: "error", message: "agy v1.2 failed 3 times, last error: x" },
      { key: "source:git", kind: "network", level: "warn", message: "offline" },
    ] }), {}, NOW);
    assert.deepEqual(got.alerts, [
      { title: "数据源 mail 认证失败", action: { open: "settings", section: "sources" } },
      { title: "agy v1.2 failed 3 times", action: { open: "settings", section: "brain" } },
    ]);
  });

  it("names the workspace and the session of a row, so the panel can act on it", () => {
    const wb = { proposal_id: "p", proposal_status: "executed", session_status: "completed", finished_at: ago(2) };
    const got = buildAttention(source({
      todos: [todo("done"), todo("planned"), todo("busy")],
      workbenches: { done: { ...wb, open_draft_count: 3 }, planned: wb, busy: { proposal_id: "p_busy", session_status: "running" } },
      sessions: [
        chat("ask", { domain: "personal", pending_question: true }), chat("old", { running: true }),
        chat("main", { domain: "all", children: [
          topic("free", "needs_owner", { proposal_id: "p_free" }), topic("c", "needs_owner", { kind: "todo", todo_id: "planned", proposal_id: "p_plan" }),
        ] }),
      ],
    }), {}, NOW);
    const about = (rows: Array<{ title: string; domain: string; proposalId: string | null }>) => rows.map((r) => [r.title, r.domain, r.proposalId]);
    assert.deepEqual(about(got.waiting), [["planned", "work", "p_plan"], ["free", "work", "p_free"], ["ask", "personal", null], ["done", "work", "p"]]);
    assert.deepEqual(about(got.running), [["old", "all", null], ["busy", "work", "p_busy"]]);
    assert.deepEqual(got.waiting.map((w) => w.turn), [wb, null, null, wb]);
  });

  it("keeps the time of a to-do that was due earlier today", () => {
    const at = (day: number, hour: number) => new Date(2026, 11, day, hour, 30).toISOString();
    const got = buildAttention(source({ todos: [
      todo("later", { due: at(26, 18), due_has_time: true }), todo("yesterday", { due: at(25, 9), due_has_time: true }),
      todo("earlier", { due: at(26, 9), due_has_time: true }), todo("day", { due: new Date(2026, 11, 26).toISOString() }),
    ] }), {}, NOW);
    assert.deepEqual(got.due.map((d) => [d.title, d.overdue, d.time]), [["yesterday", true, null], ["earlier", true, "09:30"], ["later", false, "18:30"], ["day", false, null]]);
  });

  it("accepts only places the console has", () => {
    const good = ["quick-add", { open: "todo", domain: "work", id: "t" }, { open: "topic", id: "c" }, { open: "chat", id: "c" }, { open: "settings", section: "brain" }];
    for (const action of good) assert.deepEqual(parseDesktopAction(action), action);
    for (const bad of [undefined, null, "quit", 1, {}, { open: "todo", id: "t" }, { open: "chat", id: 1 }, { open: "settings", section: "x" }]) assert.equal(parseDesktopAction(bad), null);
  });

  it("strips Markdown from titles", () => {
    assert.equal(plainTitle("**看 [MR](https://x.y/1) `a` https://z.z ：**"), "看 MR a");
    assert.equal(plainTitle("**"), "**");
  });
});

describe("tray menu", () => {
  const noop = () => {};
  const opened: unknown[] = [];
  const h: TrayMenuHandlers = { onOpen: (a) => opened.push(a), onSyncAndTriage: noop, onOpenLogs: noop, onChangeDataRoot: noop, onCheckUpdates: noop, onQuit: noop };
  const state = (attention: Attention | null, updateVersion: string | null = null): TrayState => ({ attention, shortcut: "CommandOrControl+Shift+J", updateVersion });
  const labels = (loc: "en" | "zh-CN", s: TrayState) => buildTrayTemplate(loc, s, h, NOW.getTime()).map((i) => i.label ?? "-");
  const empty: Attention = { alerts: [], waiting: [], running: [], due: [] };
  const base = ["-", "打开 Zeno", "快速记一条待办…", "-", "更多", "退出 Zeno"];

  it("is short when nothing is going on, and says when the service is down", () => {
    assert.deepEqual(labels("zh-CN", state(empty)), ["现在没有需要你处理的事", ...base]);
    assert.deepEqual(labels("zh-CN", state(null)), ["后台服务还没有就绪", ...base]);
    assert.deepEqual([trayBadge(empty), trayBadge(null), trayTooltip("en", null)], ["", "", "Zeno"]);
  });

  it("shows groups with at most five rows and counts all of them", () => {
    const action = { open: "chat" as const, id: "c" };
    const row = { action, domain: "work", proposalId: null, turn: null };
    const full: Attention = {
      alerts: [{ title: "Mail", action: null }],
      waiting: [{ kind: "plan", title: "R&D", at: NOW.getTime() - 5 * 60_000, ...row }, ...Array.from({ length: 6 }, (_, i) => ({ kind: "finished" as const, title: `t${i}`, at: null, ...row }))],
      running: [{ title: "长".repeat(40), action, domain: "work", proposalId: null }],
      due: [{ title: "a", overdue: true, time: "09:00", action }, { title: "b", overdue: false, time: "18:00", action }],
    };
    assert.deepEqual(labels("zh-CN", state(full)), [
      "需要修复", "Mail", "-", "等你处理", "批准方案：R&&D  ·  5 分钟前", "t0", "t1", "t2", "t3", "还有 2 条…", "-",
      "Zeno 处理中", `${"长".repeat(22)}…`, "-", "今天到期", "a  ·  已逾期", "b  ·  18:00", ...base,
    ]);
    assert.ok(!labels("en", state({ ...full, running: [] }, "1.2.3")).some((l) => /[一-鿿]/.test(l)));
    assert.deepEqual([trayBadge(full), trayTooltip("en", full)], ["7 !", "Zeno · 7 waiting for you · 1 to repair"]);
    const rows = buildTrayTemplate("en", state(full), h, NOW.getTime());
    for (const i of [1, 4, 9]) (rows[i].click as () => void)();
    assert.deepEqual(opened, [undefined, action, "open-queue"]);
  });

  it("opens the panel on a plain click while the service answers", () => {
    assert.deepEqual([opensPanel(false, state(empty)), opensPanel(undefined, state(empty)), opensPanel(true, state(empty)), opensPanel(false, state(null))], [true, true, false, false]);
  });

  it("needs a new menu when a row leads elsewhere, not for what only the panel shows", () => {
    const of = (id: string, session: string): string => {
      const a: Attention = { ...empty, waiting: [{ kind: "finished", title: "t", at: null, action: { open: "chat", id }, domain: "work", proposalId: "p", turn: { session_status: session } }] };
      return menuKey(buildTrayTemplate("en", state(a), h, NOW.getTime()), a);
    };
    assert.equal(of("c", "completed"), of("c", "idle"));
    assert.notEqual(of("c", "completed"), of("d", "completed"));
  });

  it("moves a new version out of the submenu", () => {
    const more = (s: TrayState) => (buildTrayTemplate("en", s, h).find((i) => i.label === "More")!.submenu as Array<{ label: string }>).map((i) => i.label);
    assert.deepEqual(more(state(empty)), ["Sync and triage now", "Open logs folder", "Data folder…", "Check for updates…"]);
    assert.ok(!more(state(empty, "1.2.3")).includes("Check for updates…") && labels("en", state(empty, "1.2.3")).includes("Update available: v1.2.3…"));
  });
});

describe("attention watcher", () => {
  it("reads at once and more often while the panel is on screen", async (t) => {
    t.mock.timers.enable({ apis: ["setTimeout"] });
    let polls = 0;
    const answer = (url: string) => (url.endsWith("sessions") ? source().chats : url.endsWith("status") ? source().status : source().overview);
    const watcher = new AttentionWatcher({
      getPort: () => 1, dismissedPath: path.join(os.tmpdir(), "zeno-no-such-file"), onChange: () => { polls++; },
      fetchFn: (async (url: string) => Response.json(answer(url))) as unknown as typeof fetch,
    });
    const after = async (ms: number) => { t.mock.timers.tick(ms); for (let i = 0; i < 5; i++) await new Promise((r) => setImmediate(r)); return polls; };
    try {
      assert.equal(watcher.current, null);
      watcher.setWatched(true);
      assert.equal(await after(0), 1);
      assert.deepEqual(watcher.current, { alerts: [], waiting: [], running: [], due: [] });
      watcher.setWatched(true);
      assert.deepEqual([await after(2_999), await after(1)], [1, 2]);
      watcher.setWatched(false);
      assert.deepEqual([await after(3_000), await after(29_000), await after(1_000)], [3, 3, 4]);
    } finally { watcher.stop(); }
  });

  it("reads the service, keeps unchanged answers, remembers dismissed turns and reports an outage", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-attention-"));
    const data = source({ todos: [todo("t")], workbenches: { t: { proposal_id: "p", session_status: "completed", finished_at: ago(1) } } });
    let unchanged = 0;
    const server = http.createServer((req, res) => {
      if (req.headers["if-none-match"] === "v1") { unchanged++; res.writeHead(304).end(); return; }
      const body = { "/api/overview": data.overview, "/api/chat/sessions": data.chats, "/api/overview/status": data.status }[req.url ?? ""];
      res.writeHead(200, req.url === "/api/overview" ? { etag: "v1" } : {}).end(JSON.stringify(body));
    });
    await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
    const seen: Array<number | null> = [];
    const make = () => new AttentionWatcher({
      getPort: () => (server.address() as { port: number } | null)?.port ?? 1, dismissedPath: path.join(dir, "dismissed.json"),
      onChange: (a) => seen.push(a && a.waiting.length),
    });
    const watcher = make();
    let later: AttentionWatcher | null = null;
    try {
      await watcher.poll();
      await watcher.poll();
      assert.deepEqual([seen, unchanged], [[1, 1], 1]);
      watcher.setDismissed({ "work:t": `t:${ago(1)}`, junk: 1 });
      watcher.stop();
      later = make();
      await later.poll();
      assert.deepEqual(seen, [1, 1, 0], "read back after a restart");
      await new Promise((r) => { server.close(r); server.closeAllConnections(); });
      await later.poll();
      assert.deepEqual(seen, [1, 1, 0, null]);
    } finally {
      watcher.stop(); later?.stop(); server.close();
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
