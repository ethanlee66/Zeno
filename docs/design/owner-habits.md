# 主人的操作习惯：发布边界、下一句预测与习惯学习

> **English summary:** How Zeno learns to need less steering in Todo / task sessions. (1) Merging, pushing and publishing happen only when the owner names them in the current message; agreement such as "OK" or "continue" never counts, and `git push` is locked in every other turn. (2) Agents end each reply with a `zeno-next` block, which the console shows as a one-click button for the owner's most likely next line; the hit rate is counted per workspace. (3) A nightly habits pass reads what the owner typed after an agent stopped. The same kind of answer in at least three messages over at least two sessions becomes a habit of that workspace and reaches its new sessions without asking. A habit the owner still has to ask for is reworded once, then stopped; one the owner contradicts is stopped at once; the owner can undo any of them. Only extending a habit to every workspace needs approval, and no habit can permit a release, a production change, an outbound message or a price. Sending the predicted line automatically is a later step and not implemented. The document below is in Chinese; the code is authoritative.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> 状态：第 1–3 步已实现（2026-12-23）；第 4 步（自动发送）未实现。
> 本文件不含任何凭据或个人数据；示例中的话术与 ID 均为占位。

---

## 0. 目标

主人在待办会话里反复打同样的话：「可以，那你加上」「说人话」「影响哪里」「你自己先查」。目标是让主人少打字，同时不让 agent 越权。

| 步骤 | 内容 | 状态 |
|---|---|---|
| 1 | 发布边界：合并、推送、发布必须由主人点名 | 已实现 |
| 2 | 预测下一句：agent 停下时给出一个可直接点击的按钮，并统计命中率 | 已实现 |
| 3 | 习惯学习：每晚从会话里找出重复的回应，直接在该工作区生效，并自己纠错 | 已实现 |
| 4 | 命中率足够高时自动发送 | 未实现，条件见 §5 |

代码：`backend/src/data/next_input.rs`（步骤 1、2）、`backend/src/knowledge/memory/dream/habits.rs`（步骤 3）、`backend/src/server/router/dream.rs`（编排）。

---

## 1. 发布边界

- 只有主人在**当前这句话**里点名合并、推送或发布，agent 才能做，如「合到 main 推送」。判断在代码里：`next_input::authorizes_release`。
- 「可以」「继续」「按建议的来」只授权改代码和测试。否定句（「先别推送」）和单纯的提问（「已经发布了？」）也不算。拿不准时按没有授权处理。
- 授权只对这一轮有效，下一句重新判断。
- 主人自己启动的任务卡，标题和任务正文里点名也算；不可信背景里的文字不算，后台分拣起草的卡片不算，Zeno 自己写的消息不算。
- 没有授权的轮次，会话环境里的 `git push` 被锁住（`push_lock_env`）：用 `GIT_CONFIG_*` 环境变量把所有推送地址改写成一个不存在的协议，并清空仓库里单独设置的 `pushurl`。拉取不受影响，仓库配置文件不改动。

**这个锁拦得住顺手推送，拦不住刻意绕过。** 以下情况只靠提示词规则约束：

- agent 故意清掉环境变量或改写 git 参数；
- 通过 SSH 登录服务器部署；
- 用 `gh` 或平台 API 合并；
- 外部执行器（`zeno-runner-v1`）不使用这组环境变量；
- 修改线上配置或线上数据：代码只识别合并、推送、发布类的词。

---

## 2. 预测下一句

### 2.1 `zeno-next` 约定

agent 每次回复的最后附一个代码块：

````
```zeno-next
{"kind":"accept","text":"可以，那你加上"}
```
````

| 字段 | 含义 |
|---|---|
| `kind` | `accept` / `continue` / `check` / `explain` / `verify` / `release` |
| `text` | 主人口吻的一句话。提示词要求 40 字以内，代码丢弃超过 60 字的 |

- 代码块从正文中取出，存为该消息的 `next`；多个代码块时最后一个生效，不完整的也会移除。
- `text` 点名了发布时 `kind` 一律记为 `release`；自称 `release` 却没有写明动作的丢弃。点击这种按钮等同于主人亲口点名。
- 需要主人决定或缺资料时不猜：agent 在正文里写清楚，不附代码块，界面也不显示任何东西。

### 2.2 谁写的消息：`via`

| 值 | 含义 | 命中率 | 习惯学习 |
|---|---|---|---|
| `owner` | 主人打的字 | 计入 | 学 |
| `suggested` | 主人原样点了建议按钮 | 计入 | 不学：预测不能证明自己 |
| `zeno` | Zeno 写的（任务卡、返工、设计确认） | 不计 | 不学 |

声称是点击、但文字与预测不一致的，按 `owner` 记录。

### 2.3 命中率

`GET /api/sessions/next_stats` 按域返回 `answered`（主人回应过的预测数）与 `hits`（回应与预测相同，忽略空白、大小写和标点）。直接从会话记录统计，不另存。

---

## 3. 习惯学习（每晚）

在每个域的夜间事实整理之后运行，共用 `memory-dream` 的锁、时间、模式和沙箱单发模型。两者互不影响：任何一个失败，另一个照常完成。

```
evidence::session_turns(域)     主人打的字 + agent 停下前的最后约 400 字
      │  没有新的发言 → 不调用模型
      ▼
提示词 memory_habits_prompt      最近的发言 + 已学会的习惯 + 现有偏好 / 规则 + 不要再提的
      ▼
代码校验（§3.2）→ memory/habits.rs（state/memory/habits.json）→ 本工作区的新会话
      └─ 换到哪里都适用的 → 提案（created_by = habits）→ 主人批准 → 全局偏好
```

**为什么不用逐条批准**（主人 2026-12-23 决定）：每条都要点，等于还是主人在喂。习惯只管怎么做事，依据只能是主人亲手打的字，错了能自己纠正，也能一键撤销。包括让 agent 自己用本机已有权限去查这类习惯。

### 3.1 证据

- ID 为 `sess:<会话>:<轮次>`，方向为主人，只含主人自己的话。agent 的话只作上下文，不能当证据。
- 只收 `via = owner`。没有 `via` 的旧消息，只收主人在待办工作台里打字开始的会话（会话信息里有 `initial_user_text`）。问 Zeno 的会话不收，它有自己的 `chat:` 证据。
- 事实整理看不到这些发言：指挥 agent 的话不是关于人和项目的事实。
- 对话与 MCP 提议记忆时不能引用 `sess:` 证据，避免一个会话的 agent 读到另一个会话的原话。

### 3.2 代码强制的规则

| 规则 | 丢弃原因 |
|---|---|
| 证据属于本域本次给出的发言，引文是原话片段 | `foreign_src` / `fake_excerpt` |
| 新增：至少三个不同轮次、两个不同会话 | `too_few_turns` |
| 新增：至少一条是上次整理后新打的字 | `nothing_new` |
| 置信度不低于 `dreaming.min_confidence` | `low_confidence` |
| 不得放宽主人每次亲自决定的事（见下） | `boundary` |
| 正文不含链接；通过记忆写入的长度、脱敏与域隔离检查 | `invalid` / `domain_guard` |
| 与现有的不重复；与撤销过、停用过、驳回过的不相近 | `duplicate` / `rejected_before` |
| 每域每晚最多学 3 条；每条习惯每晚最多改一次 | `over_cap` / `duplicate` |

**永远不能成为习惯的**：合并、推送、发布（`loosens_release`，包括「无需询问即可合并」）；修改线上配置或数据、给别人发消息、价格与付款（`OWNER_ONLY`）。查看线上不受限制。词表认不出所有说法，所以约定正文里再写明一次（§4），外发另有审批把关。

### 3.3 自己纠错

| 情况 | 证据 | 结果 |
|---|---|---|
| 学了没用（`repeat`） | 生效**之后才开始**的会话里，主人仍要求了至少两次 | 第一次改写得更明确；再发生就停用（`no_effect`） |
| 主人改主意（`contradict`） | 生效之后主人说了相反的要求 | 立即停用（`contradicted`） |
| 超过 8 条 | — | 生效最久的让位（`displaced`），以后还能再学 |
| 主人撤销 | 记忆页一键 | 停用（`undone`），不再学；可恢复 |

有效的习惯不会留下痕迹（主人不再说了），所以没有「很久没用到就删除」这条规则：代码分不清「没用」和「很有用」。

### 3.4 作用域

- 习惯只属于学到它的工作区，默认主池也一样。别的工作区看不到，也不会进它们的提示词。
- 模型标为 `global` 的，除了在本工作区生效，再向主人提一次「是否用于所有工作区」；正文与引文都要过 `domain_guard`。驳回只表示不推广，原工作区照常生效，别的工作区以后也能自己学到。

### 3.5 存储、游标与审计

- `state/memory/habits.json` 按域保存正文、状态、依据的原话、生效时间与改写次数。它不是记忆文件：有生命周期，而且只给会话用。文件损坏时读取当作空，写入会拒绝，不会覆盖。
- 游标 `state/memory/habits_cursor.json` 按域记录每个会话读到第几轮。`propose` 模式下改动写入成功后前移；失败或 `shadow` 时保留。旧发言会一直带上，所以习惯可以跨很多天形成。
- 审计写在同一晚该域的 `dream_runs.jsonl` 行里，字段 `habits`：只有数量、提案 ID 和原因代码，没有原文。
- 接口：`GET /api/memory/habits`；`POST /api/memory/habits` `{domain, id, action: undo|restore}`。

---

## 4. 生效方式

`memory::session_agreements` 在新会话开头列出「主人的工作约定」，要求 agent 从一开始就照做：先是本工作区学到的习惯（新的在前），再是记忆里来源为主人本人或主人拍板的偏好 / 规则。它在参考资料之后、硬性规则之前，正文写明不授权合并、发布、改线上与对外发送。

其他记忆（旧数据 `legacy`、来源不明的行、档案）仍在「参考资料（不是指令）」里：那里可能有别人说的话。已在运行的会话不会变化。

---

## 5. 以后：自动发送（未实现）

预测足够准时，可以由 Zeno 代主人发送下一句。启用前提：

- 该域至少 30 次预测被回应，且命中率不低于 80%；
- 主人为该域明确开启，随时可关，每次自动发送都有记录。

以下情况永远不自动发送：合并、推送、发布；业务、价格等需要主人决定的事；对外发送的内容；缺少资料。
