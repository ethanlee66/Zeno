# 回复草稿用主人的语气

> **English summary:** Every reply draft Zeno writes goes through one composing step (`backend/src/work/draft_compose.rs`) that learns tone from messages the owner really sent (`backend/src/knowledge/reply_voice.rs`). Samples are read live from the search index, from the same workspace and channel only: first the target chat, then other chats. Nothing is stored as a profile. Links and numbers in the result must come from the material, not from the samples. When composing fails, the original text is kept and marked. The owner can add a requirement per workspace (`reply_style` in `config/domains.json`).

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> 状态：已实现（2026-12-23）。
> 本文件不含任何凭据或个人数据；示例均为占位。

---

## 1. 为什么

原来三条起草路径里，两条直接保存编码 agent 自己写的文字，第三条把 Zeno 的角色人设当作语气参考。结果草稿不像主人说的话，每次都要改。

现在三条路径共用一个改写步骤，语气只从主人真实发出的消息里学。人设功能保留，只是不再作为语气参考。

## 2. 流程

| 入口 | 行为 |
|---|---|
| `zeno_draft_reply`（问 Zeno） | 只给要点，由改写步骤成文。失败就报错，不保存 |
| `zeno_save_todo_draft`（待办会话） | 先做校验，再改写；返回最终文字，agent 必须展示这一份。`exact: true` 原样保存，只用于主人已经定稿的文字 |
| 任务会话的 `DELIVERY.md` 回复草稿 | 收割时先存原稿（带「未改写」标记），再在后台改写。主人已编辑、复制或丢弃的草稿不会被覆盖 |
| 待办的消息卡片（[todo-card.md](todo-card.md)） | 材料里已有答案时，后台按要点成文；失败就不保存，也不写进待办的进展 |
| 控制台里手动编辑、`/api/outbox/upsert-todo` | 原样保存，不改写 |

提示词顺序：规则 → 本次要求（`style`）→ 工作区的「回复要求」（`reply_style`）→ 语气统计 → 语气样本 → 来源消息 → 最近消息 → 待办 → 记忆。

## 3. 取样

- 每次起草时现查 `state/search.db`，不保存语气档案。索引的 `own_text` 列保留主人消息的换行；旧索引会自动重建一次。
- **只取同一工作区、同一渠道**，绝不跨工作区。渠道为 `other` 时没有样本。
- 先取目标会话：微信按来源消息的会话 ID 找，其他情况按会话名与收件人相同来找。
- 主人 120 秒内连发的消息算一次发言，取最近 20 次。不足 15 次时用其他会话补，同类会话（单聊或群聊）优先，每个会话最多 5 次。
- 不取：超过 80 字、4 行及以上、代码块、标题、列表、表格、纯链接、媒体占位、引用的别人的话、少于 6 个字，以及和本工作区草稿几乎相同的文字（避免学到 Zeno 自己写的）。
- 样本总量约 1,600 字，另附统计：长度中位数与 90 分位、分几条发的比例、以句号结尾的比例。

草稿的 `voice` 字段记录样本来自哪里（`person` 该会话、`mixed` 该会话加其他、`workspace` 只有其他会话）、会话名和发言数，控制台在草稿下方用一行小字显示。

## 4. 核对

- 成稿里的链接和数字必须能在材料里找到：要点、本次要求、「回复要求」、来源消息、最近消息、待办或记忆。**语气样本不算材料。**
- 不通过时重试一次，前提是 90 秒总时限里还剩至少 20 秒。
- 最后过域守卫（`domain_guard`），任何路径都不能绕过。

## 5. 失败时

待办会话与任务会话保存原稿并标记 `unvoiced`，控制台显示这是 AI 原稿；主人编辑后标记消失。原稿同样要过域守卫，被拒绝就不保存。

## 6. 限制

- 核对只看链接和数字，看不出语义上的错误，发送前仍由主人确认。
- 飞书消息的索引里没有会话 ID，只能按会话名匹配；改过名的会话会退到其他会话的样本。
- 索引里的链接路径已打码，所以完整链接只能来自要点或待办。
- 保存待办草稿最长可能要等约 90 秒。
