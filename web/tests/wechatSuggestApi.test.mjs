import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

const api = await load("src/api.ts");
const { suggestRequest } = await load("src/components/wechat/autoClassify.ts");
const i18n = await load("src/i18n/index.tsx");

const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

/** Answers every request with `body` and keeps what was sent. */
function stub(body, status = 200) {
  const calls = [];
  globalThis.fetch = async (url, init) => { calls.push({ url, method: init.method, body: JSON.parse(init.body), signal: init.signal }); return new Response(JSON.stringify(body), { status }); };
  return calls;
}
async function useLocale(locale) {
  globalThis.document ??= { documentElement: {} };
  stub({ ok: true });
  await i18n.setLocale(locale);
}

const POLICY = {
  deny_chats: ["Spam"], mention_only_chats: [], allow_chats: ["Bank"], redaction_mode: "strict",
  ignore_official_accounts: true, ignore_filehelper: true, ignore_system_messages: true,
};
const DOMAINS = [{ id: "work", label: "Work" }, { id: "home", label: "Home", is_default: true }];
const rule = { workspace: "work", chat_keywords: ["Acme"], content_keywords: [], scoped_rules: [], is_default: false };
const request = suggestRequest({
  runId: "r1", scope: "all", includeMessages: false, reviewed: ["Ops"], domains: DOMAINS, routing: [{ ...rule, key: "local-only" }], policy: POLICY,
});

test("a run sends its id, the options, the reviewed names and the whole draft", async () => {
  const calls = stub({ ok: true, suggestions: [] }), ctrl = new AbortController();
  await api.suggestWechatRouting(request, ctrl.signal);
  assert.deepEqual(calls, [{
    url: "/api/wechat/routing/suggest", method: "POST", signal: ctrl.signal,
    body: { run_id: "r1", include_messages: false, scope: "all", exclude_chats: ["Ops"], draft_domains: DOMAINS, draft_routing: [rule], draft_policy: POLICY },
  }]);
});

test("cancelling names the run", async () => {
  const calls = stub({ ok: true, cancelled: true });
  assert.deepEqual(await api.cancelWechatSuggest("r1"), { ok: true, cancelled: true });
  assert.deepEqual([calls[0].url, calls[0].body], ["/api/wechat/routing/suggest/cancel", { run_id: "r1" }]);
});

test("an invalid draft keeps the server's detail in every language", async () => {
  const body = { ok: false, code: "invalid_draft", error: "wechat_routing[2]：工作区 gone 不存在" };
  for (const locale of ["zh-CN", "en"]) {
    await useLocale(locale);
    stub(body, 400);
    await assert.rejects(api.suggestWechatRouting(request), (err) => err.code === "invalid_draft" && err.message.includes(body.error));
  }
  assert.ok(api.apiErrorText(body, "").startsWith(i18n.tr().errors.codes.invalid_draft));
});

test("a cancelled run is explained in the console's language", async () => {
  await useLocale("en");
  stub({ ok: false, code: "cancelled", error: "分析已取消" }, 409);
  await assert.rejects(api.suggestWechatRouting(request), (err) => err.status === 409 && err.message === i18n.tr().errors.codes.cancelled);
});
