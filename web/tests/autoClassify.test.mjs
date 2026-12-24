import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const ac = await load("src/components/wechat/autoClassify.ts");
const { registryOf } = await load("src/components/wechat/shared.tsx");
const { sortRouting } = await load("src/components/settings/model.ts");
const { tr } = await load("src/i18n/index.tsx");

const DOMAINS = [
  { id: "work", label: "Work", color: "#111111", is_default: false },
  { id: "club", label: "Club", color: "#222222", is_default: false },
  { id: "home", label: "Home", color: "#333333", is_default: true },
];
const registry = registryOf(DOMAINS);
const BLOCKED = tr().wechat.routing.denied, mentionIn = (label) => tr().wechat.routing.mentionOnly(label);

const rule = (key, workspace, chat_keywords = [], is_default = false) => ({ key, bucket: key, workspace, chat_keywords, content_keywords: [], scoped_rules: [], is_default });
const ROUTING = [rule("w", "work", ["Acme"]), rule("c", "club", ["Chess"]), rule("h", "home", [], true)];
const POLICY = {
  deny_chats: ["Spam"], mention_only_chats: [], allow_chats: [], redaction_mode: "standard",
  ignore_official_accounts: true, ignore_filehelper: true, ignore_system_messages: true,
};
const chat = (chat_name) => ({ chat_name, chat_type: "group", last_at: null });
const suggestion = (chat_name, over = {}) =>
  ({ chat_name, chat_type: "group", last_at: null, action: "workspace", workspace: "work", confidence: "high", reason: "", evidence: "name", ...over });
const response = (over = {}) => ({
  ok: true, ai_called: true, used_messages: false, model: "m1", analyzed_chats: 0, reviewed_chats: [], kept_default: 0, unanswered: 0, remaining: 0, total_unrouted: 0,
  suggestions: [], pattern_suggestions: [], cleanup: [], ...over,
});
const pick = (over = {}) => ({ chats: [], patterns: [], cleanup: [], ...over });
const to = (chat_name, action, workspace = null) => ({ chat_name, action, workspace });
const preview = (selection, names, over = {}) => ac.previewSelection({ routing: ROUTING, policy: POLICY, selection, chats: names.map(chat), registry, ...over });
const names = (list) => list.map((s) => s.chat_name);

// b. Defaults

test("only confident workspace suggestions and blacklisted clean-ups are checked", () => {
  const data = response({
    suggestions: [
      suggestion("Sure"), suggestion("Unsure", { confidence: "low" }), suggestion("Ads", { action: "deny", workspace: null }),
      suggestion("Notices", { action: "mention_only" }), suggestion("Nowhere", { workspace: null }),
    ],
    pattern_suggestions: [{ workspace: "work", pattern: "Team", matched_chats: ["Team A"], reason: "" }],
    cleanup: [{ workspace: "work", pattern: "Old", kind: "dead", reason: "" }, { workspace: "work", pattern: "Spam", kind: "blacklisted", reason: "" }],
  });
  const sel = ac.defaultSelection(data);
  assert.deepEqual(names(sel.chats), ["Sure"]);
  assert.deepEqual(sel.patterns, []);
  assert.deepEqual(sel.cleanup, [{ workspace: "work", pattern: "Spam" }]);

  const all = ac.selectionOf(ac.checkAll(ac.newReview(data)));
  assert.deepEqual([all.chats.length, all.patterns.length, all.cleanup.length], [5, 1, 2]);
});

test("a target changed by hand replaces the suggested one", () => {
  const review = ac.newReview(response({ suggestions: [suggestion("Sure")] }));
  review.targets.set("sure", { action: "deny", workspace: null });
  assert.deepEqual(ac.selectionOf(review).chats, [to("Sure", "deny")]);
});

// c. Apply

test("applying writes rules and policy and leaves the input alone", () => {
  const before = structuredClone([ROUTING, POLICY]);
  const { routing, policy } = ac.applySelection(ROUTING, POLICY, pick({
    chats: [to("Book club", "workspace", "club"), to("Ads", "deny"), to("Notices", "mention_only"), to("Alerts", "mention_only", "work")],
    patterns: [{ workspace: "work", pattern: "Team", matched_chats: [] }], cleanup: [{ workspace: "work", pattern: "acme" }],
  }));
  assert.deepEqual(routing.map((r) => r.chat_keywords), [["Team", "Alerts"], ["Chess", "Book club"], []]);
  assert.deepEqual(policy, { ...POLICY, deny_chats: ["Spam", "Ads", "Notices", "Alerts"], mention_only_chats: ["Notices", "Alerts"] });
  assert.deepEqual([ROUTING, POLICY], before);
});

test("nothing selected changes nothing, and entries are not added twice", () => {
  const none = ac.applySelection(ROUTING, POLICY, pick());
  assert.ok(none.routing === ROUTING && none.policy === POLICY);
  const again = ac.applySelection(ROUTING, POLICY, pick({ chats: [to(" spam ", "deny"), to("ACME", "workspace", "work")] }));
  assert.ok(again.policy === POLICY);
  assert.deepEqual(again.routing.map((r) => r.chat_keywords), [["Acme"], ["Chess"], []]);
});

test("blocking an @me-only chat drops its @me-only entry, so it is really blocked", () => {
  const policy = { ...POLICY, deny_chats: ["Notices"], mention_only_chats: ["Notices", "Other"] }, selection = pick({ chats: [to("Notices", "deny")] });
  assert.deepEqual(ac.applySelection(ROUTING, policy, selection).policy.mention_only_chats, ["Other"]);
  assert.deepEqual(preview(selection, ["Notices"], { policy }).conflicts, []);
});

test("a chat covered by a selected rule of the same workspace gets no rule of its own", () => {
  const patterns = [{ workspace: "work", pattern: "Team", matched_chats: ["Team A", "Team B"] }];
  const { routing } = ac.applySelection(ROUTING, POLICY, pick({ chats: [to("Team A", "workspace", "work"), to("Team B", "workspace", "club")], patterns }));
  assert.deepEqual(routing.map((r) => r.chat_keywords), [["Acme", "Team"], ["Chess", "Team B"], []]);
});

test("applying to the stored order gives the same match order as applying to the sorted one", () => {
  const stored = [ROUTING[2], ROUTING[1], ROUTING[0]], selection = pick({ chats: [to("Book club", "workspace", "club"), to("Ops", "workspace", "work")] });
  const sorted = ac.applySelection(sortRouting(stored, registry), POLICY, selection).routing;
  assert.deepEqual(sortRouting(ac.applySelection(stored, POLICY, selection).routing, registry), sorted);
});

// c. Conflicts

test("a selection that works out has no conflicts", () => {
  const chats = [to("Book club", "workspace", "club"), to("Ads", "deny"), to("Notices", "mention_only"), to("Alerts", "mention_only", "work")];
  assert.deepEqual(preview(pick({ chats }), names(chats)), { conflicts: [], collateral: [] });
});

test("an earlier workspace's rule that wins is reported with the rule", () => {
  const selection = pick({ chats: [to("Team dinner", "workspace", "club")], patterns: [{ workspace: "work", pattern: "Team", matched_chats: ["Team dinner"] }] });
  assert.deepEqual(preview(selection, ["Team dinner"]).conflicts, [{ chat: "Team dinner", actual: "Work", by: "Team" }]);
});

test("a chat caught by another chat's block is reported with that entry", () => {
  const selection = pick({ chats: [to("AI", "deny"), to("AI lab", "workspace", "work")] });
  assert.deepEqual(preview(selection, ["AI", "AI lab"]), { conflicts: [{ chat: "AI lab", actual: BLOCKED, by: "AI" }], collateral: [] });
});

test("a blocked chat that an @me-only entry keeps, and an @me-only chat a rule moves, are conflicts", () => {
  const policy = { ...POLICY, deny_chats: ["Ops"], mention_only_chats: ["Ops"] };
  assert.deepEqual(preview(pick({ chats: [to("Ops ads", "deny")] }), ["Ops ads"], { policy }).conflicts, [{ chat: "Ops ads", actual: mentionIn("Home"), by: "Ops" }]);
  const moved = pick({ chats: [to("Team news", "mention_only")], patterns: [{ workspace: "work", pattern: "Team", matched_chats: ["Team news"] }] });
  assert.deepEqual(preview(moved, ["Team news"]).conflicts, [{ chat: "Team news", actual: mentionIn("Work"), by: "Team" }]);
});

test("choosing a workspace that no longer exists is a conflict", () => {
  assert.deepEqual(preview(pick({ chats: [to("Ops", "workspace", "gone")] }), ["Ops"]).conflicts.map((c) => [c.chat, c.actual]), [["Ops", "Home"]]);
});

// c. Collateral

test("blocking or assigning a short name reports the other chats it catches", () => {
  const listed = ["AI", "ai news", "Chess AI", "Acme", "Lunch"];
  assert.deepEqual(preview(pick({ chats: [to("AI", "deny")] }), listed).collateral, [
    { chat: "ai news", from: "Home", to: BLOCKED }, { chat: "Chess AI", from: "Club", to: BLOCKED },
  ]);
  assert.deepEqual(preview(pick({ chats: [to("AI", "workspace", "work")] }), listed).collateral, [
    { chat: "ai news", from: "Home", to: "Work" }, { chat: "Chess AI", from: "Club", to: "Work" },
  ]);
});

test("a rule's announced chats are no surprise, others and unchecked suggestions are", () => {
  const selection = pick({ patterns: [{ workspace: "work", pattern: "Team", matched_chats: ["Team A", "Team B"] }] });
  const listed = ["Team A", "Team B", "Chess Team"];
  assert.deepEqual(preview(selection, listed).collateral, [{ chat: "Chess Team", from: "Club", to: "Work" }]);
  assert.deepEqual(preview(selection, listed, { suggested: ["team b"] }).collateral.map((c) => c.chat), ["Team B", "Chess Team"]);
});

test("an announced chat that ends up blocked is still reported", () => {
  const selection = pick({ chats: [to("Team", "deny")], patterns: [{ workspace: "work", pattern: "Team", matched_chats: ["Team A"] }] });
  assert.deepEqual(preview(selection, ["Team", "Team A"]).collateral, [{ chat: "Team A", from: "Home", to: BLOCKED }]);
});

test("cleaning up a rule reports chats it still routes, but not blocked ones", () => {
  const cleanup = [{ workspace: "work", pattern: "Acme" }];
  assert.deepEqual(preview(pick({ cleanup }), ["Acme", "Acme Spam"]).collateral, [{ chat: "Acme", from: "Work", to: "Home" }]);
});

test("a given overview is used instead of computing it again", () => {
  const empty = { chats: new Map(), outcomes: new Map(), hits: new Map(), counts: new Map() };
  assert.deepEqual(preview(pick({ chats: [to("AI", "deny")] }), ["AI", "AI news"], { before: empty }).collateral, []);
});

test("the preview also covers names only the response knows", () => {
  const data = response({
    suggestions: [suggestion("Ops")], reviewed_chats: ["ops", "Kept"], pattern_suggestions: [{ workspace: "work", pattern: "T", matched_chats: ["Team A"], reason: "" }],
  });
  assert.deepEqual(names(ac.previewChats([chat("Lunch")], data)), ["Lunch", "Ops", "Kept", "Team A"]);
});

// e. Batches

test("the next batch keeps the owner's choices and only checks what is new", () => {
  const dead = { workspace: "work", pattern: "Old", kind: "dead", reason: "" }, spam = { workspace: "work", pattern: "Spam", kind: "blacklisted", reason: "" };
  const review = ac.newReview(response({
    analyzed_chats: 6, kept_default: 2, unanswered: 1, remaining: 9, reviewed_chats: ["A", "B", "C", "K1", "K2"],
    suggestions: [suggestion("A"), suggestion("B", { confidence: "low" }), suggestion("C", { action: "deny", workspace: null })],
    pattern_suggestions: [{ workspace: "work", pattern: "Team", matched_chats: ["Team A"], reason: "first" }], cleanup: [dead, spam],
  }));
  review.checked.delete(ac.chatItemKey({ chat_name: "A" }));
  review.checked.delete(ac.cleanupItemKey(spam));
  review.checked.add(ac.chatItemKey({ chat_name: "B" }));
  review.targets.set("b", { action: "workspace", workspace: "club" });

  const merged = ac.mergeBatch(review, response({
    model: null, ai_called: false, analyzed_chats: 4, kept_default: 1, unanswered: 1, remaining: 5, total_unrouted: 30, reviewed_chats: ["D", "E", "K3"],
    suggestions: [suggestion("D"), suggestion("E", { action: "mention_only" }), suggestion(" a ", { workspace: "club" })],
    pattern_suggestions: [{ workspace: "work", pattern: "team", matched_chats: ["team a", "Team B"], reason: "" }, { workspace: "club", pattern: "Team", matched_chats: [], reason: "" }],
    cleanup: [spam, { workspace: "club", pattern: "Ads", kind: "blacklisted", reason: "" }],
  }));
  const { data } = merged, sel = ac.selectionOf(merged);
  assert.deepEqual(names(data.suggestions), ["A", "B", "C", "D", "E"]);
  assert.deepEqual(sel.chats, [to("B", "workspace", "club"), to("D", "workspace", "work")]);
  assert.deepEqual(data.pattern_suggestions.map((p) => [p.workspace, p.pattern, p.matched_chats.length]), [["work", "Team", 2], ["club", "Team", 0]]);
  assert.deepEqual(data.cleanup.map((c) => c.pattern), ["Spam", "Ads"]);
  assert.deepEqual(sel.cleanup, [{ workspace: "club", pattern: "Ads" }]);
  assert.deepEqual([data.remaining, data.total_unrouted, data.model, data.ai_called], [5, 30, "m1", true]);
  assert.deepEqual(data.reviewed_chats.toSorted(), ["A", "B", "C", "D", "E", "K1", "K2", "K3"]);
});

test("counts add up over batches without counting a resent chat twice", () => {
  const first = response({ analyzed_chats: 4, kept_default: 1, unanswered: 2, suggestions: [suggestion("A")] });
  const second = response({ analyzed_chats: 3, kept_default: 1, unanswered: 0, suggestions: [suggestion("B"), suggestion("C")] });
  const { data } = ac.mergeBatch(ac.newReview(first), second);
  assert.deepEqual([data.analyzed_chats, data.kept_default, data.unanswered], [5, 2, 0]);
  assert.equal(data.analyzed_chats, data.suggestions.length + data.kept_default + data.unanswered);
});

test("reviewed names that differ only in case or spaces count once", () => {
  assert.deepEqual(ac.mergeNames(["Ops", "Lunch"], ["ops ", "Dinner"]).length, 3);
});

test("closing without applying brings dropped suggestions back, but not chats that stay put", () => {
  const data = response({ reviewed_chats: ["Acme Lab", "Mum"], suggestions: [suggestion("Acme Lab")] });
  assert.deepEqual(ac.withoutSuggested(["Earlier", "acme lab ", "Mum"], data), ["Earlier", "Mum"]);
});
