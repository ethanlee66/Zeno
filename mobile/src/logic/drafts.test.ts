/// <reference types="node" />
import assert from "node:assert/strict";
import { test } from "node:test";
import { forgetDrafts, newestDraft, parseOutboxDraft, rememberDraft, watchDrafts } from "./drafts.ts";
import { parseSpawnStatuses } from "./spawns.ts";
import { buildMobileHtmlDocument, htmlQueriesOf, parseHtmlPage, readableSource, withReply } from "./htmlView.ts";

test("parseOutboxDraft parses status, voice attribution and unvoiced flag defensively", () => {
  assert.equal(parseOutboxDraft({}), null);
  const d = parseOutboxDraft({
    id: "od_example",
    domain: "work",
    channel: "feishu",
    to: "Alice",
    text: "Got it, will send by 5pm.",
    intent: "Confirm schedule",
    todo_id: "t1",
    status: "copied",
    voice: { level: "person", chat: "Alice", turns: 8 },
  });
  assert.deepEqual(d, {
    id: "od_example",
    domain: "work",
    channel: "feishu",
    to: "Alice",
    text: "Got it, will send by 5pm.",
    intent: "Confirm schedule",
    todoId: "t1",
    status: "copied",
    voice: { level: "person", chat: "Alice", turns: 8 },
    unvoiced: false,
    updatedAt: 0,
  });

  const raw = parseOutboxDraft({ id: "od_1", to: "Bob", text: "Hi", status: "odd", unvoiced: true, voice: { level: "bad", turns: 3 } });
  assert.deepEqual([raw?.status, raw?.voice, raw?.unvoiced], ["draft", null, true]);
});

test("parseSpawnStatuses and parseHtmlPage read defensively", () => {
  const spawns = parseSpawnStatuses([
    {
      proposal_id: "p1",
      domain: "work",
      title: "Investigate bug",
      state: "running",
      started_at: "2026-12-25T10:00:00Z",
      latest_text: "Checking logs",
    },
    {},
  ]);
  assert.equal(spawns.length, 1);
  assert.deepEqual([spawns[0]?.id, spawns[0]?.state, spawns[0]?.latestText], ["p1", "running", "Checking logs"]);

  assert.equal(parseHtmlPage({ page: null }), null);
  const page = parseHtmlPage({ page: { title: "Chart", html: "<div>hi</div>", height: 420 } });
  assert.deepEqual(page, { title: "Chart", html: "<div>hi</div>", height: 420 });
});

test("htmlQueriesOf picks completed show_html steps and buildMobileHtmlDocument injects CSP and theme", () => {
  const queries = htmlQueriesOf(
    [
      { id: "1", tool: "show_html", detail: "Chart", state: "ok", args: { title: "Chart" }, at: "2026-12-25T10:00:00Z", durationMs: 200 },
      { id: "2", tool: "show_html", detail: "Fail", state: "ok", args: { title: "Fail" }, output: '{"ok": false, "error": "bad"}' },
      { id: "3", tool: "Bash", detail: "ls", state: "ok", args: { title: "No" } },
    ],
    "main",
  );
  assert.deepEqual(queries, [{ id: "1", session: "main", title: "Chart", at: "2026-12-25T10:00:00Z", durationMs: 200 }]);

  const doc = buildMobileHtmlDocument(
    '<div style="height:50vh" data-reply="Option A">Pick</div>',
    "dark",
    {
      shell: "#0f1014",
      ink: "#f2f3f7",
      pill: "#252832",
      inkMuted: "#989db0",
      card: "#1c1e26",
      line: "#323644",
      brand: "#ef4023",
      onBrand: "#ffffff",
      live: "#4ade80",
      danger: "#fb7185",
    },
    800,
  );
  assert.ok(doc.includes("default-src 'none'"));
  assert.ok(doc.includes("color-scheme:dark"));
  assert.ok(doc.includes("ZenoBridge"));
  assert.ok(doc.includes("height:400px"));
});

test("a chat read again does not bring the old text of a draft back", () => {
  const at = (text: string, updated_at: string) => parseOutboxDraft({ id: "od_1", text, updated_at })!;
  const written = at("Hi", "2026-12-25T10:00:00Z");
  const edited = at("Hello", "2026-12-25T10:05:00Z");
  assert.equal(newestDraft(written), written);
  let told = 0;
  const stop = watchDrafts(() => told++);
  rememberDraft(edited);
  stop();
  assert.equal(told, 1);
  assert.equal(newestDraft(written), edited);
  // Changed on the computer since.
  const later = at("Hello there", "2026-12-25T10:09:00Z");
  assert.equal(newestDraft(later), later);
  forgetDrafts();
  assert.equal(newestDraft(written), written);
});

test("a picked answer replaces the pick before it and keeps what was typed", () => {
  assert.equal(withReply("", "A", ""), "A");
  assert.equal(withReply("A", "B", "A"), "B");
  assert.equal(withReply("My words", "A", ""), "My words\nA");
  assert.equal(withReply("My words\nA", "B", "A"), "My words\nB");
  assert.equal(withReply("I take A", "B", "A"), "I take A\nB");
  assert.equal(readableSource(`<img src="data:image/png;base64,${"A".repeat(200)}">`), '<img src="data:image/png;base64,…">');
});
