# 待办的消息卡片

> **English summary:** An open to-do with a source message is shown as a message card: who asked what, where one could start, up to three actions a click starts in the to-do's session, and a reply draft when the answer is already known. `backend/src/brain/todo_cards.rs` writes the cards in the background, one tool-less call per workspace batch; `backend/src/todo_card.rs` stores them outside the to-do's markdown. Nothing is ever sent, and a click never counts as the owner's own words. The document below is in Chinese.

> 状态：已实现（2026-12-28）。
> 本文件不含任何凭据或个人数据；示例均为占位。

## 1. 数据

- 每个工作区一个文件 `state/todo_cards/<domain>.json`，按待办 id 存卡片。待办的 markdown 不变，也不知道卡片的存在。
- `lead`（发送人、会话、时间、消息 id、飞书会话链接）来自来源消息，不经过模型。`body`、`actions`、`reply_points` 由模型写。
- 待办被删除或工作区不存在时，卡片一起清掉。合并工作区后，卡片在目标工作区重写。

## 2. 谁来写、什么时候写

- `zeno-server` 每 30 秒看一次待办、卡片、配置和同步状态，有变化才跑一轮；没有变化时每 10 分钟一轮，只为到期的重试。分拣不等它，待办先出现，卡片随后补上。
- 只写未完成、有来源消息、还没有卡片的待办，新的优先。每轮最多 20 条，每个工作区一次调用最多 10 条。
- 调用前先记次数。失败后隔 10 分钟、1 小时、6 小时再试，共 4 次，之后不再试。
- 停用 AI 引擎或关掉自动分拣时不写卡片，只更新「已回复」和清理。演示模式不运行。
- 提示词里只有本工作区的待办、消息、记忆和反馈；结果过密钥打码和域守卫。用量记为 `todo_card`。

## 3. 可点的动作

- 最多 3 个，中文不超过 30 字、英文不超过 80 字。过长、重复或带有合并、推送、发布授权的直接丢掉，不截断。
- 点击时服务端按 id 取卡片里存的原文发送，先标记已用，所以连点只会开始一轮。会话正在运行时排队，从队列撤回后可以再点。
- 这句话记为 `via: "card"`：不算主人亲口说的，不进习惯学习，也不放开 `git push`。

## 4. 现成的回复

只有同时满足这些条件才起草：对方在等答复、材料里已有答案（`reply_points`，其中的链接和数字要能在材料里找到）、「自动写回复草稿」已打开、主人还没回复、待办没有任何草稿。成文走 [reply-voice.md](reply-voice.md) 的同一步骤，失败就不保存。草稿只供复制，Zeno 不会发送。

## 5. 「你已回复」

由规则判断，不用模型。主人自己的消息满足任一条就算：

- 引用来源消息，或在它的话题里回复；
- 在同一单聊里晚于来源消息；
- 在同一会话里，并且分拣把它记到了这条待办上。

是否完成仍由分拣决定。邮件没有这项判断。

## 6. 反馈

| 反馈 | 去向 |
|---|---|
| 不该是待办 | 写入 `state/decisions.json`，分拣把它当作近期驳回 |
| 赞、动作没用、回复不对、事实有误 | 每个工作区保留最近 10 条，写下一批卡片时参考 |

改主意或取消时，之前的记录一起撤回。
