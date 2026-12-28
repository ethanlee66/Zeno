import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

const { splitProgress } = await load("src/utils/cockpit.ts"); // Before the stand-ins below: it reads more of the page.
globalThis.window ??= { localStorage: { getItem: () => null, setItem() {} } };
globalThis.document ??= { documentElement: {} };
const { mayHaveCard } = await load("src/utils/todoCard.ts");
const api = await load("src/api.ts");
const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

test("later progress stays in sight, the background is folded away", () => {
  const timeline = "12-20 09:30 客户来问；12-21 10:00 已经回复";
  assert.deepEqual(
    splitProgress(["客户问接口什么时候好", "更新（2026-12-24）：已回复", "**闭环（2026-12-25）**：已解决", "更新接口文档给客户", timeline, "进展：等确认"]),
    {
      progress: ["更新（2026-12-24）：已回复", "**闭环（2026-12-25）**：已解决", timeline, "进展：等确认"],
      background: ["客户问接口什么时候好", "更新接口文档给客户"],
    },
  );
});

test("only a to-do made from a message may have a card", () => {
  assert.deepEqual([[], ["id:reply-alice"], ["id:reply-alice", "om_a1"]].map(mayHaveCard), [false, false, true]);
});

test("a card action is sent by its id, without a message", async () => {
  const bodies = [];
  globalThis.fetch = async (_url, init) => {
    bodies.push(JSON.parse(init.body));
    return new Response(JSON.stringify({ ok: true }), { headers: { "content-type": "application/json" } });
  };
  await api.sendSessionMessage({ scope: { domain: "work", todoId: "t1" }, card_action: "a1", model: "m" });
  await api.sendTodoCardFeedback({ domain: "work", todo_id: "t1", vote: null });
  assert.deepEqual(bodies, [
    { domain: "work", todo_id: "t1", card_action: "a1", model: "m" },
    { domain: "work", todo_id: "t1", vote: null },
  ]);
});
