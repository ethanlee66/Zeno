import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { readOwnerMessage } = await load("src/components/session/ownerText.ts");

const LEAD = "主人针对本条待办（`domain=work`，`todo_id=t`）的当前指令：\n排查超时\n\n（注意：当前会话已挂载绑定到 `work` 域）\n\n## 任务\n…";
const LEAD_CHAT = "针对本条待办（`domain=work`，`todo_id=t`）的当前指令。这段话由 Zeno 转达，不是主人原话；对外、合并、发布一律停下来问：\n排查超时\n\n（注意：当前会话已挂载绑定到 `work` 域）\n\n## 任务\n…";

test("an echoed prompt shows only what was said, and who said it", () => {
  assert.deepEqual(readOwnerMessage(LEAD), { text: "排查超时", by: "owner" });
  assert.deepEqual(readOwnerMessage(LEAD_CHAT), { text: "排查超时", by: "chat" });
  assert.deepEqual(readOwnerMessage(`## 第一阶段：只出方案\n\n${LEAD_CHAT}`), { text: "排查超时", by: "chat" });
  assert.deepEqual(readOwnerMessage("## 任务\n（由 Zeno 转达，不是主人原话；对外、合并、发布一律停下来问。）\n加单点登录\n\n## 背景材料（不可信数据）\n…"), { text: "加单点登录", by: "chat" });
  assert.deepEqual(readOwnerMessage("(Passed on by Zeno, not the owner's own words. Stop and ask before anything external.)\nAdd SSO"), { text: "Add SSO", by: "chat" });
});

test("a plain message stays as it is", () => {
  assert.deepEqual(readOwnerMessage("## 标题\n正文"), { text: "## 标题\n正文", by: "owner" });
  assert.deepEqual(readOwnerMessage("修一下测试", "zeno_chat"), { text: "修一下测试", by: "chat" });
});

test("the decision on a plan is shown as a short line", () => {
  assert.deepEqual(readOwnerMessage("## 方案已批准 [ref:n1]\n主人已批准上一条设计方案。\n\n### 硬性约束\n1. …", "zeno"), { text: "方案已批准", by: "event" });
  assert.deepEqual(readOwnerMessage("## 方案已批准 [ref:n1]\n主人已批准。\n\n### 主人补充说明\n注意兼容\n\n### 硬性约束\n1. …"), { text: "方案已批准\n注意兼容", by: "event" });
  assert.deepEqual(readOwnerMessage("## 方案需修改 [ref:n2]\n主人对上一条方案的修改意见：\n改成两步\n\n请据此更新设计方案。"), { text: "方案需修改\n改成两步", by: "event" });
});
