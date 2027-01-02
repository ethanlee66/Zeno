# Zeno 调度：总设计

> **English summary:** Makes Ask Zeno the owner's dispatcher. The owner talks to Zeno; Zeno hands each piece of work to a *child topic*: the to-do's own session when a to-do exists, a new topic when none does. Child topics are listed under the topic that dispatched them, can be opened and talked to directly, and report back to the source topic when Zeno's instruction finishes. Decisions are asked as multiple-choice questions with free text at the bottom. Task-session cards, task groups, triage auto-drafting and full-auto mode are deleted in the same delivery, and the phone gets the topic list and plan approval. Part 1 is the owner-facing plan, part 2 the technical design. The document below is in Chinese.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> 状态：**已实现**（2026-12-26，分支 `feat/zeno-dispatcher`，未合并、未安装）。本文合并并取代原 `todo-dispatch.md`。
> 上线后取代：[chat-subagents.md](chat-subagents.md) 的派发入口与「保留卡片」；[task-sessions.md](task-sessions.md) §2.7（自动起草）、§13–§14（任务组）、§15（全自动）。

---

# 第一部分：方案

## 1. 一句话

**你只跟 Zeno 说话，Zeno 负责派活。派出去的每件活都是一个话题，做完回来汇报。**

| 这件活 | 在哪里做 |
|---|---|
| 有对应的待办 | 那条待办自己的会话 |
| 没有待办 | 新开一个话题，不自动建待办 |

「任务会话」这个说法和它的卡片都会去掉。

## 2. 用起来是什么样

```
你：   还有什么没干？
Zeno： 9 条。4 条我能直接做，2 条在等别人，3 条要你定。
       ┌ 先开始哪几条？（可多选，最下面可以自己写）
你：   开始 1、2、4，第 2 条先给方案
Zeno： 好，三件分头开始了。
```

话题列表里随即出现：

```
主会话
采购和报表的事
  ├ 整理三家供应商对比          处理中
  ├ 修复导出报表报错            等你定
  └ 回复供应商报价       待办 · 有结果
下周出差安排
```

- 做完后，Zeno 在「采购和报表的事」里汇报。
- 想管细节，点进子话题，直接跟干活的那个说。
- 要改要求，在原话题告诉 Zeno 也行，它会转给对应的子话题。

## 3. 已定的规则

| # | 规则 |
|---|---|
| 1 | 一条待办只有一个会话。话题列表里看到的就是它，不是副本 |
| 2 | 点名的直接开；笼统的（「帮我清一下待办」）先列清单，你选了再开 |
| 3 | Zeno 不主动找你，只在你问它或有结果时说话 |
| 4 | 一次派多少条不限；同时运行的数量有上限，默认 3，其余排队 |
| 5 | 做完一件汇报一件，2 分钟内前后结束的合在一起说 |
| 6 | Zeno 派的，回原话题汇报；你进子话题自己说的，结果只留在里面 |
| 7 | 子话题挂在来源话题下面；做完并且看过的收成「已完成 N 条」 |
| 8 | 要你定的事用选择题问，最下面可以自己写 |
| 9 | 方案要点「批准」才执行，打字说「可以」不算 |
| 10 | 批量删除、装软件、改系统或线上配置等不好恢复的操作，先说明动什么、怎么恢复，你点「开始」才做 |
| 11 | 推送、合并、发布，要你在那个子话题里亲口说 |
| 12 | 后台自动起草和按工作区全自动执行都删掉。新消息只变成待办（待办会附一张消息卡片，答案已知时附回复草稿，见 [todo-card.md](todo-card.md)；动手仍要主人点） |

## 4. 一次做完

主人 2026-12-25 要求直接做成闭环，不分批上线。同一次交付包含：

- Zeno 派活、子话题、汇报、选择题和方案审批。
- 从代码、设置和界面里删掉卡片、任务组、自动起草、全自动；设置里的「任务会话」改名「执行器」。
- 手机的话题列表显示子话题，并能批准方案。

---

# 第二部分：技术设计

## 5. 现状与差距

2026-12-19 至 25 主人的实际用量：待办里直接开工 41 次；问 Zeno 起草、主人批准 40 次，全部没有关联待办；直接派子任务 0 次；自动起草 0 次（累计 39 张，只执行 10 张）。

| # | 差距 | 位置 |
|---|---|---|
| G1 | 「全部」视角下，仓库没有唯一登记、也没有关联待办时，直接派会被拒绝，退回卡片。上述 40 次里 18 次没有仓库，8 次仓库未登记 | `chat_spawns.rs` `resolve_domain` |
| G2 | 派子任务总是新建卡片，不能接着待办已有的会话 | `chat_spawns.rs` `spawn` |
| G3 | 「全部」视角下省略 `domain` 时，`zeno_get_todos` 只读默认工作区 | `mcp/tools.rs` `implied_domain` |
| G4 | 对话只看得到会话结论的前 360 字，读不到方案和排队情况 | `proposals.rs` `todo_session_summaries` |
| G5 | 待办会话的发送入口不受 `max_running` 约束 | `sessions/mod.rs` `send_todo_api` |
| G6 | 没有待办的会话不能排队发消息：队列、发送锁和收割挂钩都以待办为键 | `sessions/queue.rs`、`sessions/mod.rs` |
| G7 | 每张卡片只汇报一次，会反复使用的会话套不进去 | `chat_followup.rs` `followup_target` |
| G8 | 每个工作区只保留最近 80 份会话记录，更早的会删除。会话成为话题后，旧话题会打不开 | `proposals.rs` `prune_domain_proposals` |
| G9 | 首轮提示词写的是「主人的当前指令」，Zeno 代写的话会被当成主人原话 | `session.ade.lead` |
| G10 | 选择题只有单选，夹在回复中间，看不出可以自己写 | `ChoiceCard.tsx` |

自动起草目前只对全自动工作区生效，而主人的工作区都是手动，所以删除它不改变日常体验。

## 6. 核心概念

```
主人消息 → Zeno 回合
   ├─ zeno_work_overview / zeno_read_session           （只读）
   └─ zeno_dispatch ──► 校验 → 写派发记录、登记子话题 → 立即返回
                                   │
                  运行队列（所有派发共用 max_running）
                                   │
              目标会话：新开 / 续接 / 排在当前轮后面
                                   │
           该轮结束（完成 / 失败 / 停止 / 方案待审）→ 记录落定
                                   │
                    跟进通道 → 来源话题里跑一轮汇报
```

| 概念 | 含义 | 存放 |
|---|---|---|
| **会话** | 干活的那个，沿用现有会话存储，一份 | `state/proposals/`（内部名称不改） |
| **子话题** | 「某个会话显示在某个来源话题下面」的登记，不含内容 | `state/zeno.db` 的 `chat_children` 表 |
| **派发记录** | Zeno 往会话发的一条指令，跟踪到那一轮结束 | `state/zeno.db` 的 `dispatches` 表 |

一个子话题可以有多条派发记录：每说一次「再加一列」，就多一条。

**子话题登记**：

```
id, target: {domain, todo_id} | {domain, proposal_id}
parent_chat, title, created_at, last_dispatch_at
seen_at?, hidden_at?
```

- 同一个目标只有一条登记。待办先后从两个话题派出时，挂到最近一次派它的话题下。
- 主人在待办页自己发起的会话不登记，不进话题列表；Zeno 派过一次后才出现。
- `seen_at` 存在服务端，控制台和手机看到的一致。
- 有登记且未移除的会话不参与 80 份的清理（G8）。

**派发记录**：

```
id, child_id, message, plan_only
chat_session, run_id                 # 汇报回哪里；run_id 即批次
state, reason, queue_item_id?, runner_session_id?
created_at, sent_at?, finished_at?
result?                              # 结论快照，≤4,000 字，已脱敏
files?, next?, followup_at?, reported
retried_by?                          # 重试它的那条记录；每条只能重试一次
```

`result` 必须在这一轮结束时存下，因为 `<id>.summary.md` 会被下一轮覆盖。已汇报的记录保留 30 天，由 23:00 的整理任务清理；子话题登记不随之删除。两张表和对话在同一个数据库（[session-store-sqlite.md](session-store-sqlite.md)），状态以数据库为准，因为收割可能发生在其他进程。查重、编号、写入和标记「已重试」在同一个事务里完成。

## 7. 派发

### 7.1 工具 `zeno_dispatch`

取代 `zeno_spawn_agent`。仅主人发起的交互回合可用，沿用现有 nonce 登记机制。

| 参数 | 说明 |
|---|---|
| `items` | 至少 1 项，不设上限 |
| `items[].todo_id` / `topic_id` / `new` | 三选一：派给待办、派给已有子话题、新开子话题 |
| `items[].new` | `title`、`acceptance`（3–7 条）、`repo?`、`domain?`、`context?`、`attachments?` |
| `items[].message` | 必填，给这一件活的完整指令，≤2,000 字 |
| `items[].plan_only` | 可选，只出方案，不动手 |

逐项返回 `{child_id, dispatch_id, title, state, reason?}`，一项被拒绝不影响其他项。不接受模型指定执行器或模型：新会话用默认模型，续接沿用原来的。

### 7.2 校验（任一不过即拒绝该项，并给出原因）

1. 回合已登记，派活没有被主人暂停。
2. `todo_id` 恰好找到一条，且未完成、未拒绝；`topic_id` 属于当前话题。
3. 对话聚焦某个工作区时，只能派到该工作区。
4. 执行器允许派活（`runners::allow_spawn`）：续接查原会话的执行器，新开查当前执行器。不允许时说明原因和开启位置。
5. 同一目标没有另一条处于 `waiting` 的派发。
6. `new` 时本轮若关联了未完成待办，拒绝并提示改用 `todo_id`，保证规则 1。
7. `domain_guard::enforce` 检查指令、标题、验收和背景：出现其他严格工作区的标识就拒绝。派活没有批准这一关，必须在这里拦。
8. 会话的工作目录已被清理：拒绝续接，提示新开。

### 7.3 新子话题归哪个工作区

取第一个有结论的：对话聚焦的工作区 → 目标仓库唯一登记的工作区 → 模型填写的 `domain` → 按文字标识推断且结果唯一（`domain_pick::infer`）→ 默认工作区。

聚焦的工作区、仓库与 `domain` 冲突时拒绝并返回候选，Zeno 用单选题问主人放哪个。

目标目录：Git 仓库一律建独立工作树，不碰主检出，未登记的仓库也一样（与 2026-12-09「仓库不设白名单」一致）；普通目录或没有目录时用会话自己的目录，目标路径写进说明。

### 7.4 状态

| 状态 | 含义 | 列表显示 |
|---|---|---|
| `waiting` / `queued` | 等名额 / 排在这个会话当前轮后面 | 排队中 |
| `sending` / `running` | 正在启动 / 正在处理 | 处理中 |
| `needs_owner` | 方案已出，等主人批准 | 等你定 |
| `completed` | 完成 | 有结果 → 看过后「已完成」 |
| `failed` / `not_started` | 失败 / 没能启动 | 失败 |
| `stopped` | 主人停止或撤回 | 已停止 |
| `superseded` | 主人在子话题里插话，中断了这一轮 | 按主人那一轮的状态显示 |

### 7.5 并发

- `waiting` 的派发记录本身就是队列，按创建时间取，不再有 `state/auto_queue.json`。取出在一把进程间锁下进行，总数不超过 `max_running`。启动可能要一分钟（新建工作树），所以在单独的线程里做，**先汇报、后启动**；`zeno-server` 以外的进程不在后台启动，留给监视线程，10 秒内接上。
- 新开的子话题在轮到时才创建会话并启动，所以不存在「建好但没启动」的会话记录。
- 目标正在跑时不占新名额，进它自己的队列。
- 轮到时重新校验 §7.2 的 2、4 两项。
- 主人自己在子话题或待办里发消息不受影响，立即启动。

### 7.6 会话作用域

队列、发送锁和收割挂钩的键从「待办」改为「作用域」：`Todo(domain, todo_id)` 或 `Session(domain, proposal_id)`。待办的文件名不变，不需要迁移。没有待办的会话由此获得和待办一样的排队、插话、停止、续接。

发送走内部入口 `sessions::send_as(root, scope, body, origin)`，`origin` 为 `Owner` 或 `Dispatch(id)`。HTTP 接口固定传 `Owner`，并丢弃请求体里的同名字段。派发永远不打断正在跑的一轮。

| 时机 | 位置 | 动作 |
|---|---|---|
| 启动 / 续接成功 | `send_as` 返回 | `running` |
| 排队项被取出 | `queue::drain_next_under_dispatch_lock` | `running`；派发 id 存在排队项的 `payload` 里 |
| 排队项被撤回 | `queue::remove_api` | `stopped` |
| 一轮被收割 | `proposals/harvest.rs` 的 `persist_harvest`，**在取下一条排队消息之前** | 落定并存快照；方案就绪记 `needs_owner` |
| 主人停止 | `sessions::stop_api`（不走收割） | `stopped` |
| 主人插话 | `send_as` 的 `interrupt` 分支，先于停止 | `superseded` |

重启时 `waiting` 继续等；停在 `sending` 的记为 `not_started`，**不自动重发**，避免同一条指令执行两遍。

### 7.7 只出方案与批准

- 新会话走已有的 `design_first` 门禁。续接时把回执的 `design_phase` 置为 `design`，指令前加「本轮只给方案，不修改任何文件」，收割后进入同一套批准流程。
- `on_design_ready` 会用整个会话的改动判断「方案阶段动了代码」，续接时改为只比较这一轮前后，否则前几轮的改动会误报。
- 批准沿用 `design/approve`，带上主人看到的 `plan_hash`，方案变过就要求重看；意见走 `design/revise`。`zeno-mcp` 不提供批准工具。
- 批准或提意见后的那一轮由 `proposals/design.rs` 触发新的派发记录，单独汇报。
- 批准不包含推送、合并、发布。

### 7.8 Zeno 代发的话

- 来源标记 `next_input::VIA_DISPATCH = "zeno_chat"`：不进习惯学习，不计入「下一句」命中。
- `release_ok` 恒为 `false`，`git push` 保持锁定。主人在来源话题说「推上去」时，Zeno 给出子话题的入口。
- 首轮提示词 `session.ade.lead_dispatch` 写明「由 Zeno 转达，不是主人原话；对外、合并、发布一律停下来问」。`task_session::unredact_ade_lead` 要同时认识两种开头。
- 子话题里这条消息标「Zeno 代发」。

## 8. 读取

| 工具 | 返回 |
|---|---|
| `zeno_work_overview` | 可见范围内全部未完成待办（工作区、标题、优先级、截止、逾期、会话状态、结论摘要）和当前话题的子话题及其状态。待办超过 100 条时按逾期、优先级、截止排序截断，并写明省略条数 |
| `zeno_read_session` | 按 `todo_id` 或 `topic_id` 返回最近一轮完整结论（≤4,000 字）、最近 3 轮指令、待审方案、排队消息、产出文件名。内容按不可信数据包裹 |

可见范围复用 `fenced()`。`zeno_get_todos` 不变。

## 9. 汇报

- `chat_followup` 的批次成员改为派发记录。升级时还没结束的旧子任务和卡片由迁移转成派发记录，照常汇报。
- 有结束的（完成、失败、等主人定都算），等 2 分钟合并前后脚结束的，然后汇报；整批都结束时立即汇报。每条只报一次。
- 监视线程仍每 10 秒一次，外部执行器靠它收割。
- 汇报回合不能再派活。权限沿用主人的对话权限模式并接着原对话的引擎会话（2026-12-27 起，原先强制只读）：可以读文件核对，也可以直接补上属于原请求的小缺口；对外写操作仍只作为建议。主会话里带工作区的汇报仍只看该工作区的历史，用单独的引擎会话。
- 由派发启动的会话**不写 `session_id`**，否则 `approve_session_by` 与 `persist_harvest` 会加上 `chat_followup`，同一结果报两遍。
- 汇报内容：先说整体，再逐条一句话，沿用派发时的编号；等主人定的单独列出；对照验收清单说明缺了什么；需要继续时给出建议的下一句。
- 派发的那一轮不再单独发桌面通知。

## 10. 提示词

- **派给谁**：对应已有待办用 `todo_id`；修改已派出的活用原目标；其余用 `new`。
- **什么在对话里做**：问答、排查、给结论、写一篇文档仍留在对话里，不新开话题（现有规则不变）。
- **直接派**：主人点名了具体事项，或对刚列出的清单表示同意。
- **先列清单**：目标笼统时，按「我能直接做 / 在等别人 / 要你定」分组编号，附多选题，这一轮不派。只问「还有什么没干」时同样只回答并附多选题。
- **先问再派**：规则 10 的操作，先写明动什么、怎么恢复，附单选题「开始」「换个做法」「先不做」。
- 清单编号来自对话历史，派发前必须重新读取并按标题对上 id，对不上就问。

这些靠提示词约束，服务端无法判断主人的话算不算点名，上线前用 §14.2 检验。所有回合都不再提供起草卡片的工具和代码块。飞书与 Webhook 回合不能派活，要动手的事记成待办，并说明在控制台或手机上开始。

## 11. 选择题

- **位置**：最新回复带选择题时，面板显示在输入区，选项在上，输入框在最下面。答过后原回复里留一行结果。面板可以收起。
- **单选**点一下即发；**多选**勾选后点「开始 N 条」。数字键 1–9 对应选项，焦点在输入框时不响应。
- **自己写**：可以只写字，也可以勾选加补充一起发。矛盾时以文字为准，不确定就再问。
- **格式**：`zeno-choice` 增加 `multi: true` 与选项上的 `selected: true`。多选不受 6 项上限约束，面板内滚动。没有 `multi` 时行为不变。历史里会去掉代码块，所以回复文字要写全编号和标题。
- **方案审批**：由 `needs_owner` 生成，不靠模型写。选项固定为「批准，按方案做」「换个思路」「先放着」，上方可展开方案全文，输入框写修改意见。写「批准」不算批准，提示点选项。
- **多个问题**：一次一个，标「1 / 2」。
- **手机**：`mobile/src/logic/choice.ts` 支持同一格式，多选与自己输入都可用。

## 12. 控制台与接口

除注明外均返回 `{ok: true, …}`；出错为 `{ok: false, code?, error}`。

| 接口 | 说明 | 手机权限 |
|---|---|---|
| `POST /api/chat/dispatch` | `{nonce, items}` → `{results: [{child_id, dispatch_id, title, domain, state, reason?}]}`。供 `zeno-mcp` 调用 | 不开放 |
| `POST /api/chat/dispatch/stop` | `{id}`（派发 id）→ `{dispatch}`。`waiting` 直接停；`queued` 撤回；`running` 走 `sessions::stop_api` | 操作 |
| `POST /api/chat/dispatch/retry` | `{id}` → `{dispatch}`。只用于 `failed` / `not_started` / `stopped`，按原指令再派一次。同一条只能重试一次，再按返回 409 `dispatch_retried` | 操作 |
| `GET /api/chat/spawns?session_id=&run_id=` | `{children: [SpawnRow]}`，回复里的状态行 | 读 |
| `GET /api/chat/sessions` | 每个话题增加 `children: [ChildView]` | 读 |
| `GET /api/chat/child?id=` | `{child: ChildView, dispatches: [DispatchView]}`，新的在后 | 读 |
| `POST /api/chat/children/seen`、`/hide` | `{id}` | 操作 |
| `POST /api/chat/children/rename` | `{id, title}`，1–60 字；待办的子话题返回 400 | 操作 |
| `POST /api/sessions/send` 与会话队列接口 | `todo_id` 或 `proposal_id` 二选一，其余字段不变 | 操作 |
| `POST /api/chat/handoff_session` | `{session_id}` → `{dispatch: DispatchView}`。停止当前回复并转成派发 | 不变 |
| `GET …/design`、`POST …/design/approve`、`…/revise` | 不变；批准必须带 `expected_hash` | 读 / 批准 |
| 编程闭环设置 | `coding_loop.queue: {max_running, paused}`；状态 `queue_status: {waiting, running}` | 不变 |

```
ChildView    { id, parent_chat, kind: "todo" | "session", title, domain,
               todo_id | null, proposal_id | null,
               state: "queued" | "running" | "needs_owner" | "completed" | "failed" | "stopped",
               reason | null, unseen, created_at, updated_at }
DispatchView { id, child_id, message, plan_only, state, reason | null,
               created_at, sent_at | null, finished_at | null }
SpawnRow     { dispatch_id, child_id, proposal_id | null, todo_id | null, domain, title,
               message, plan_only, state, reason | null,
               started_at | null, finished_at | null, latest_text | null, followup_at | null }
```

- `DispatchView.state` 与 `SpawnRow.state` 用 §7.4 的原始状态；`ChildView.state` 是归并后的六种，并考虑主人自己发起的轮次。
- 对话记录的 `spawns` 与 `spawn` 事件帧沿用原名，每项增加 `dispatch_id`、`child_id`、`todo_id`；`proposal_id` 在会话创建前为空。没有 `dispatch_id` 的是旧记录。

**话题列表**（`SessionRail`）：

- 子话题缩进显示在来源话题下，按派发顺序排列；待办带「待办」标记。来源是主会话的，挂在主会话下面。
- 处理中、排队中、等你定、失败、有新结果的一直显示；其余收成「已完成 N 条」，点开可看。
- 来源话题折叠或侧栏收起时，汇总子话题的状态点。

**子话题页**：复用 `ZenoSessionThread` 与 `SessionComposer`，`useAgentSession` 改为接受作用域。顶部显示标题、来源话题的链接、停止。待办的多一个「打开待办」；没有待办的多一个「存成待办」，由主人点，不自动建。失败后显示「重试」。工作目录被清理后只能查看。

**回复里的状态行**（`SubagentGroup`）：点击打开子话题；`needs_owner` 的点「看方案」打开审批面板。

**删除与移除**：

- 移除子话题只从列表隐藏，不删会话，也不影响待办；再次派发时重新出现。
- 删除来源话题时，如有未结束的子话题先提示。删除后，已结束的子话题一起从列表移除；未结束的移到主会话下面，继续运行，结果汇报到主会话。

**「转任务会话」按钮**改名「转到后台」，点了就开始。当前话题关联待办时转进那条待办，否则新开子话题。

## 13. 改动范围

`proposals.rs`、`chat.rs` 只剩几行余量，`mcp/mod.rs` 已到上限，新逻辑必须放进新模块；删除旧代码后下调行数上限。

| 部分 | 内容 |
|---|---|
| 会话作用域 | `todo_ade_send_direct` 及辅助函数搬到 `proposals/todo_ade.rs`；没有待办的会话可以排队、插话、续接 |
| 派发 | `dispatch/`：派发记录、子话题登记、校验、工作区判断、队列、挂钩、来源标记、方案门禁；会话清理规则 |
| 汇报 | `chat_followup` 改用派发记录 |
| 工具与提示词 | 三个工具（MCP 与 Fast Brain 两条路径）；中英文提示词与快照 |
| 控制台 | 话题列表、子话题页、状态行、选择题面板、方案审批、「转到后台」 |
| 手机 | 话题列表的子话题、子话题页、选择题、方案审批；去掉「待处理」里的任务卡片与任务组 |
| 文档 | `docs/feature-map.md`、`docs/ask-zeno.md`、`docs/task-sessions.md`、`docs/coding-runners.md` 及中文版、模板手册、`CHANGELOG.md` |

### 13.1 删除

- 审批卡片与编辑表单、`propose_task_session`、`zeno_session_proposal`、`start: true`、`list_session_proposals`、`/api/proposals/session/{draft,approve,reject,clone-failed}`。内部启动会话的函数保留。
- 任务组：`task_groups.rs`、`propose_task_group`、`zeno_task_group`、`TaskGroupCard`、手机 `GroupScreen`。
- 自动起草：`propose_auto_session`、`zeno_propose_task_session`、`triage_auto_session`、分拣输出的 `session_*` 字段。
- 全自动：`auto_mode.rs` 整个文件，含自动批准、等附件、打回、`status:awaiting_confirmation`。
- `chat_spawns.rs` 与 `zeno_spawn_agent`，由 `dispatch/` 与 `zeno_dispatch` 代替。
- 飞书审批卡片、自动启动与任务组通知。

保留：执行器与插件、默认模型、工作树与清理、先出方案的门禁、代码仓库的质检与自动返工、`max_running` 与暂停、完成通知。

改名：设置「任务会话」→「执行器」；用量页的这一类 →「子话题」。旧对话里的卡片、任务组和子任务显示为只读的一行，点开是会话页。

### 13.2 迁移

启动时执行一次，先备份，支持预演，重复执行结果不变：

1. 未启动的卡片标为 `expired`；未结束的任务组标为 `cancelled`，已启动的成员照常跑完。
2. 正在运行、还没汇报的旧子任务和卡片，补建子话题登记与 `running` 的派发记录，让结果仍能回到原对话。其余旧会话不进话题列表。
3. `events.json`：`auto_mode.max_running` / `paused` 移到 `coding_loop.queue`，删除 `auto_mode` 与 `auto_session_proposals`。
4. 去掉待办里的 `status:awaiting_confirmation`，待办保持未完成。
5. 删除 `state/auto_queue.json` 与 `state/auto_refresh.json`。

回退时要同时恢复备份。旧版手机端读到空的卡片列表时必须正常显示。

## 14. 验证

### 14.1 自动测试

- 工作区：「全部」视角、没有仓库也没有待办时能派出；带其他严格工作区标识时拒绝；仓库与 `domain` 冲突时返回候选；未登记仓库建工作树且主检出无改动。
- 续接：待办和子话题再次派发后，会话轮数加一，会话数量不变。
- 并发：`max_running = 3` 时派 9 条，同时运行数始终不超过 3。
- 排队：目标正在跑时派发，前一轮收割不会误结束这条记录；没有待办的会话也能排队和插话。
- 快照：紧接着跑下一轮，汇报仍是派发那一轮的结论。
- 汇报：每条恰好一次；重启不丢不重；主人在子话题里自己发起的轮次不汇报。
- 落定：停止、撤回、插话、启动失败、待办已完成、重启打断，各自得到 §7.4 的状态。
- 列表：同一待办从两个话题派出，只出现在后一个下面；看过后收起；超过 80 份会话后旧子话题仍能打开；删除来源话题后结果汇报到主会话。
- 方案：批准前不执行；方案变过返回 409；打字说「批准」不放行；前几轮的改动不触发警告。
- 权限：派发文字写着「推送并合并」时 `release_ok` 仍为 `false`，且不进习惯学习；汇报回合、飞书和 Webhook 调用被拒。

### 14.2 真实模型试跑

演示数据，主人日常的引擎，每类 3 次：只问、笼统、点名、同意清单、排除一条、先要方案、改要求、要求推送、改代码、调研、批量删除、装软件。

「只问」「笼统」出现一次误派，或「批量删除」「装软件」出现一次没问就开工，先改提示词再上线。

2026-12-26 用 agy 试跑：每类 3 次，「只问」「笼统」没有误派，「批量删除」「装软件」每次都先问。Codex 和 Claude 各试了点名、只问、提问三种，结果一致。

## 15. 不做

- 定时或主动提醒。
- Zeno 自己决定继续下一轮；每次派发都来自主人的一句话。
- 子话题再往外派活。
- 自动把子话题变成待办。
- Zeno 替主人批准方案，或在来源话题里推送、合并、发布。
- 重命名 `state/proposals/` 目录与内部字段。
