# 问 Zeno 子任务（Chat Sub-agents）设计

> **English summary:** Lets the Ask Zeno chat agent start task sessions directly as *sub-agents*: a new tool `zeno_spawn_agent` creates a task-session card and queues it to start at once (no owner approval), several may run in parallel, the reply shows them inline with live status, and when all sub-agents of a turn finish the server runs an automatic follow-up turn in the same chat so the agent checks and summarizes the results. Approval cards stay for work the owner wants to review first. External writes stay draft-only; spawning is limited to runners the owner allows. The document below is in Chinese.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> **已被 [zeno-dispatcher.md](zeno-dispatcher.md) 取代（2026-12-26）**：`zeno_spawn_agent`、每条消息最多 5 个的上限和「保留卡片」已删除，改为 `zeno_dispatch`、子话题与派发记录；自动汇报通道沿用，批次成员改为派发记录。下文保留为历史设计。
>
> 状态：**M1–M4 已实现**（2026-12-14，分支 `feat/chat-subagents`）。实现与设计的出入见 §9（M3 见 §9.1）。
> 依据：主人 2026-12-14 的三项拍板（§0.2）；现有实现 `proposals.rs`、`auto_mode.rs`、`runners/`、`task_groups.rs`、`chat.rs`、`chat_queue.rs`、`chat_runlog.rs`、`chat_permissions.rs`、`mcp/`；参考 [task-sessions.md](task-sessions.md)、[coding-runners.md](coding-runners.md)。

---

## 0. 背景与拍板

### 0.1 出发点

参照 Claude Code 的子智能体用法：主智能体自己判断要不要拆分，直接派出几个子任务并行执行，自己继续做手上的部分；子任务结束后结果回到主智能体，由它核对、汇总后回复主人。

Zeno 现在的任务会话与之相比有三处差距：

| # | 差距 | 位置 |
|---|---|---|
| G1 | 对话只能起草卡片，必须主人批准（或本轮原话要求「直接开始」）才启动 | `chat.rs:1434` `maybe_auto_start`、`proposals.rs:1222` `approve_session_by` |
| G2 | 运行中的子任务在对话里看不到实时状态，要去卡片上看 | `SessionApprovalCard` 单卡轮询 |
| G3 | 结果不回到对话：任务组汇总也只写一条被动 `system_event`，不触发新一轮；`system_event` 不进对话历史，模型只在主会话上下文里看到截断的 180 字 | `task_groups.rs:718`、`chat.rs:2059`、`chat.rs:1843` |

### 0.2 主人拍板（2026-12-14）

| # | 决策 | 落地 |
|---|---|---|
| 1 | 子任务**不需要批准**，直接启动 | §2。对外写操作仍只起草；只在主人允许的 runner 上派（§2.6） |
| 2 | 子任务结束后**自动触发**主智能体跟进 | §3 |
| 3 | **保留卡片**，用于主人想先看计划再决定的情况 | §5 |

前置（同日已改）：对话按工作类型决定是否交给任务会话，不再按步数（`chat_rules.md` 第 6 条）。本设计只改变「交出去之后怎么做」：默认直接派子任务，派不了（§2.5）就退回起草卡片。

---

## 1. 总体流程

```
主人消息 → 对话回合（主智能体）
             ├─ zeno_spawn_agent × N ──► 服务端：校验 → 建卡（带 spawn 标记）→ 进自动队列 → 立即返回 queued
             │                              └─ 队列在后台线程启动（受 max_running 约束）
             ├─ 主智能体继续做自己的部分 / 结束本轮
             └─ 回复内嵌「N 个子任务」分组（实时状态）
服务端子任务监视（每 10 秒）──► 子任务终态 → 收割（含全部收割后钩子）
                         └─ 本轮的子任务全部终态 → 跟进通道：会话空闲时运行一轮「子任务跟进」
                                                     └─ 主智能体核对交付、汇总、回复主人
```

同一对话回合派出的子任务构成一个**批次**（批次 id = 该回合的 `run_id`），整批结束后只跟进一次。

---

## 2. 派出子任务

### 2.1 工具

新增工具 `zeno_spawn_agent`（对话专用 MCP 工具；Fast Brain 引擎在进程内提供同名工具）：

| 参数 | 说明 |
|---|---|
| `title` | 一句话标题 |
| `prompt` | 任务说明与简短计划（同卡片 `prompt`） |
| `acceptance` | 3–7 条可核对的验收陈述 |
| `repo` | 可选：代码仓库名或本机目录；留空用独立会话目录。Git 仓库强制 `use_worktree` |
| `context` / `attachments` | 可选，同卡片 |

不接受模型指定 `domain`（§2.3）。返回 `{proposal_id, state: "queued" | "refused", reason?}`；工具调用不等待启动，更不等待结束。

### 2.2 可信绑定：子任务登记表

聊天 MCP 工具跑在独立的 `zeno-mcp` 进程，`McpActor.session` 是自报的。现有权限通道（`chat.rs:2375-2378`）只在「审查」模式 + claude 引擎下建立，不能直接复用。新增**子任务登记表**（服务端内存）：

1. 每个交互回合开始时（任意引擎、任意权限模式）登记 `nonce → {session_id, run_id, domain, todo_id, origin, spawned: 0}`，回合结束注销。
2. `spawn_url` + `nonce` 通过 MCP 配置的环境变量传给 `zeno-mcp`；agy 通过已有的继承环境变量方式传入（`brain/providers.rs:1286-1289`）。
3. `zeno_spawn_agent` 把参数 POST 到 `spawn_url` 带上 `nonce`；服务端按 `nonce` 找登记项，找不到（回合已结束、伪造）即拒绝。会话、回合、域、待办全部取自登记项。
4. 跟进回合（§3.3）不登记，因此不能派子任务（§2.4）。

### 2.3 域

- 回合在具体域内：子任务属于该域。
- 回合在「全部」视角（主会话）：只有服务端能确定唯一的域时才派——`repo` 是某个域登记的仓库，或本轮关联的待办属于某个域；否则拒绝，模型改为起草卡片（卡片可推断域并由主人确认）。模型不能自己指定域，避免把一个域的信息带进另一个域、又没有卡片让主人看到。

### 2.4 上限

| 上限 | 值 | 说明 |
|---|---|---|
| 每个主人回合 | 5 个 | 与任务组子卡上限一致 |
| 嵌套 | 不允许 | 跟进回合不能派子任务，要重做只能起草卡片（首版去掉多层派生，杜绝循环） |
| 每天 | 不设每日上限 | 与全自动执行一致，仅受每轮 5 个、并发上限 `max_running` 与执行器 `allow_spawn` 约束 |

超出时工具返回 `refused` 与原因，不建卡。

### 2.5 建卡与启动

1. 用 `proposals::create_session_proposal` 建卡，`created_by: "ask_zeno_spawn"`，新增字段 `spawn: {chat_session, run_id, followup_at?}`。域隔离校验照旧。新卡为 `pending_approval`，此时用 `auto_mode::ineligible` 做资格检查（拒绝主检出目录、跨域仓库、未登记目标）。
2. 一律进入现有自动队列（`with_queue` + `PUMP_LOCK`，保证不超 `max_running`）：
   - 队列条目新增 `spawn` 标记；`pop_next` 不因「域不是全自动」把它踢回手动（`auto_mode.rs:320-324`）；
   - 子任务条目排在分拣自动条目之前；
   - 启动走新入口 `approve_spawn`，`approved_by: "chat_agent"`：不触发全自动专属的强制验收与「已自动启动」通知（`auto_mode.rs:131`、`:380-390`、`proposals.rs:1488`）。
3. 启动在 pump 的后台线程里做（`approve_session_by` 会同步准备工作区并调用 `runners::start_session`，`proposals.rs:1262-1289`，连派 5 个放在工具调用里会超时）。
4. 全自动模式被主人暂停时（`auto_mode.rs:343`）：子任务也不启动，工具返回 `refused`，模型改为起草卡片。

**派不了时一律退回卡片**：域不确定、资格不符、超上限、自动模式暂停、runner 未允许（§2.6）。

### 2.6 安全底线

- 子任务的会话规则不变：对外写操作（推送、合并、发消息、发邮件、改线上配置）只起草。但这条只靠提示词约束（`session_code_rules.md:10`），实际能否越界取决于 runner：codex 默认 `workspace-write` 沙箱（`runners/codex.rs:81`，可被配置放宽）、agy 有终端沙箱（`runners/agy.rs:116-117`）、opencode 没有沙箱参数（`runners/opencode.rs:117-118`）、外部插件（含当前在用的 `external:t3`）对 Zeno 不透明。
- 因此每个 runner 增加开关 `allow_spawn`：codex（沙箱为 `workspace-write` 或更严时）与 agy 默认开；opencode 与外部插件默认关，由主人在「设置 → 任务会话」里显式打开。未开的 runner 上派子任务一律退回卡片。
- 主人已决定为当前在用的 `external:t3` 打开 `allow_spawn`（§7.1）：子任务按 T3 线程自身的权限设置运行，对外写操作只靠提示词约束，主人知情接受。部署时在 `config/runtime.json` 的 `task_runner.external.t3` 写入 `allow_spawn: true`。
- 子任务卡片在任务会话列表里照常可见，主人随时可以停止。

---

## 3. 完成后自动跟进

### 3.1 统一收割

收割的后续钩子（设计就绪、验收入队、`task_groups::check_join`、`auto_mode::tick`）现在只在 `zeno-event-router` 里跑（`events/mod.rs:124-150`），服务端的 `refresh_session_status`（`proposals.rs:1619-1627`）会跳过大部分。抽出 `harvest_one_with_hooks(card)`，event-router 的定时收割与服务端监视都调用它；`persist_harvest` 持卡片锁、写过 `harvested_at` 后不再重复（`proposals.rs:1444-1446`），谁先到谁跑钩子。

### 3.2 子任务监视（zeno-server 内）

- 每 10 秒扫描带 `spawn` 且 `followup_at` 为空的卡片（不另建批次文件，批次由 `spawn.run_id` 归组；启动时重建内存索引，因此重启后自动恢复）。
- 对已到终态（completed / failed / cancelled）但未收割的子任务立即 `harvest_one_with_hooks`。
- 批次内全部收割完 → 交给跟进通道。
- 超时：批次中**最后一个子任务开始运行**满 60 分钟仍有未结束的，先对已结束的发一次部分跟进（每批最多一次），其余结束后再跟进一次。
- 不等独立验收：跟进回合由主智能体自己核对；已配置的独立验收照常异步运行，结果显示在卡片上。

### 3.3 跟进通道与跟进回合

**不走主人消息队列**。主人队列会因 `needs_owner`、`session_pending`、重启暂停（`chat_queue.rs:183-195`）、满 10 条（`:153`）而挂起，跟进不应受这些影响。跟进通道规则：

- 只在会话空闲时运行（会话正在跑回合就等它结束，在每次回合结束时与监视线程里各检查一次）；排在主人队列之前；只在运行出错时停下并提示。
- 占用一个对话并发名额（`chat_max_concurrent`，默认不限；设了 `CHAT_MAX_CONCURRENT` 时名额满则等待）。
- 会话已删除：改投主会话事件（同任务组 `deliver` 的兜底）。

跟进回合的输入与留痕：

- 输入由服务端按固定模板生成，不作为主人消息：原始请求；每个子任务的标题、终态、`DELIVERY.md`（不可信数据包裹，单个截到 4,000 字）、产出文件列表、卡片 id；要求逐项核对验收、汇总给主人、不原样转贴。
- 运行参数：`owner_intent = false`（不触发「直接开始」）、不按模板做记忆检索与技能匹配、权限模式强制为「审查」且自动拒绝（同外部渠道，`chat.rs:2338`）、不登记子任务（§2.2，不能再派）。模型仍可在回答里起草卡片。
- 会话记录新增一种记录类型 `subagent_report`：保存截断后的跟进输入（各子任务标题 + 终态 + 交付摘要，总计 ≤1,500 字），**保留在对话历史里**（不同于 `system_event`），之后的回合能看到汇总回复针对的是什么。完整交付留在各卡片上。
- 主人回合派出子任务不计为「需要主人处理」：子任务不发 `proposal` 帧（改发 `spawn` 帧）、不写入回复的 `proposal_ids`；`session_pending`（`chat_queue.rs:251-252`）排除带 `spawn` 的卡片。

---

## 4. 控制台

### 4.1 回复内嵌分组

回复里的 `zeno_spawn_agent` 步骤合并显示为一个分组：

```
▣ 3 个子任务 · 2 个运行中 · 4分12秒                       ⌄
   ● 修复 org-search 上限       运行中   2分05秒   正在运行测试…
   ● 403 文案                   已完成   1分40秒
   ○ 更新 AGENTS.md             排队中
```

- 数据：新接口 `GET /api/chat/spawns?session_id=&run_id=`，返回每个子任务的标题、域、卡片 id、状态（排队 / 运行 / 完成 / 失败 / 已停止）、开始与结束时间、最新一段输出。有未结束的子任务时每 5 秒轮询，全部结束后停止。
- 每行可停止；点击在侧边抽屉里打开现有 `SessionApprovalCard`（控制台没有路由，不做深链）。
- 首版不显示「当前第几步」：runner 只在每轮结束时写回文本（`managed_cli.rs:372`），只显示最新输出与用时。

### 4.2 跟进回合

`subagent_report` 显示为系统气泡「3 个子任务已结束」，可展开看各子任务终态，下面是主智能体的汇总回复。后台会话照常显示未读点与完成提示。

### 4.3 i18n

新增文案放 `ask.subagents` 命名空间，中英文同步，遵守 `web/AGENTS.md` 的字号与组件规则。

---

## 5. 提示词分工

`chat_rules.md` 第 6 条的任务类型不变，只改「怎么交出去」（中英文同步）：

- **默认**：用 `zeno_spawn_agent` 直接派子任务；能拆成独立部分的就并行派多个；派完可以继续做能在对话里完成的部分。工具返回 `refused` 时按原因改为起草卡片。
- **起草卡片**（`zeno_session_proposal` / 任务组）：主人要求先看方案（「先给我方案」「先别动」），或改动大、方向不清、需要主人先拍板时。
- **跟进回合**：逐个核对交付是否满足验收，汇总给主人；失败的说明原因，需要重做时起草卡片。

`chat_cli_turn.md`、`chat_capabilities.md`、工具说明（`prompts.rs`）同步调整；提示词快照按预期更新。

### 5.1 与引擎自带子智能体的分工

对话引擎本身也有子智能体：agy 的 `invoke_subagent`（Zeno 已把它的 `subagent_info` 显示为工具步骤，`brain/providers.rs:789`、`:845`）以及 `/swarm`、`run_workflow`、后台任务；Claude Code 的 Agent 工具。两者不是一回事：

| | 引擎自带子智能体 | Zeno 子任务（`zeno_spawn_agent`） |
|---|---|---|
| 生命周期 | 绑在这一轮对话上，主回合结束或被取消即停止 | 独立运行，不受对话结束或 Zeno 重启影响 |
| 权限与工作区 | 继承对话的权限与可读目录，无 worktree 隔离 | 独立 worktree / 会话目录，按 runner 沙箱运行 |
| 结果回传 | 直接回到主智能体上下文 | 服务端监视 + 跟进回合（§3） |
| 主人可见可控 | 只是一个工具步骤，Zeno 管不到数量、停不了单个、无记录 | 卡片、逐个停止、交付说明、验收记录 |
| 引擎 | 各引擎不同，Fast Brain 没有 | 所有引擎通用 |

规则沿用第 6 条的分界：**留在对话里的事**（问答、排查、调研）可以自由使用引擎自带子智能体并行加速，Zeno 不做额外处理；**应交给任务会话的事**（改代码、批量或不可逆改动、长时间任务等）一律用 `zeno_spawn_agent`，不得用自带子智能体在对话里完成。提示词在 `chat_rules.md` 第 6 条后加一句（中英文同步）：「引擎自带的子智能体只用于对话内的调研和排查；改代码、批量改动、长时间任务一律用 `zeno_spawn_agent`。」

自带子智能体继承对话本身的权限，不引入超出对话的新风险。后续可选：把自带子智能体的步骤也渲染进同样的「N 个子智能体」分组（只有开始 / 结束事件，无逐步进度），不在本期范围。

---

## 6. 改动范围与里程碑

| 里程碑 | 内容 | 主要文件 |
|---|---|---|
| M1 派出 | 子任务登记表与 `spawn_url`、`zeno_spawn_agent`（MCP + Fast Brain）、域判定、上限与每日计数、建卡 + 队列 `spawn` 条目 + `approve_spawn`、runner `allow_spawn`、`spawn` 帧、`session_pending` 排除 | `chat.rs`、`brain/providers.rs`、`mcp/*`、`proposals.rs`、`auto_mode.rs`、`runners/*`、`chat_queue.rs` |
| M2 跟进 | `harvest_one_with_hooks`、服务端监视、批次汇合与超时、跟进通道、跟进回合模板与运行参数、`subagent_report` 记录 | 新 `chat_spawns.rs`、`proposals.rs`、`events/mod.rs`、`chat.rs` |
| M3 控制台 | 内嵌分组、`/api/chat/spawns`、抽屉打开卡片、跟进气泡、设置里的 `allow_spawn` 开关、i18n | `web/src/components/ask/*`、设置页、`api.ts`、`types.ts`、`i18n` |
| M4 提示词与文档 | §5 规则、快照、`docs/ask-zeno.md`（中英）、`CHANGELOG.md` | `scripts/prompts/*`、`backend/src/prompts.rs` |

测试一律用临时数据根和假 runner。M1 覆盖：伪造 / 过期 nonce 被拒、全部视角域判定、上限、自动模式暂停与 runner 未允许时退回。M2 覆盖：重启恢复、部分跟进只发一次、会话删除兜底、跟进不被主人队列暂停卡住、跟进回合不能派子任务。

在独立 worktree 开发（Zeno.app 直接跑主检出的构建产物），合并后再部署。

---

## 7. 主人拍板（2026-12-14，原待确认项）

1. **为 `external:t3` 打开 `allow_spawn`**（§2.6）。
2. **跟进粒度：按批次**——一个主人回合派出的子任务全部结束后跟进一次（§3.2）；超时部分跟进每批最多一次。
3. **名额：与全自动队列共用 `max_running`（默认 3）**，子任务条目排在分拣自动条目之前（§2.5）。

---

## 8. v1 → v2 修正（按代码核实）

| v1 假设 | 实际 | v2 改法 |
|---|---|---|
| 复用权限通道的 nonce | 只在审查模式 + claude 时建立（`chat.rs:2375`） | 独立登记表，所有交互回合都登记（§2.2） |
| 直接 `approve_spawn` + 复用 pump | 绕过 `PUMP_LOCK` 会超名额；`pop_next` 踢掉非全自动域条目；`approve_auto` 带来强制验收与通知 | 一律入队，`spawn` 条目豁免，独立 `approved_by`（§2.5） |
| 子任务卡不触发 `session_pending` | 排队中的卡是 `pending_approval`，会挂起队列 | 排除带 `spawn` 的卡（§3.3） |
| 跟进放进主人消息队列 | 会被 needs_owner / 重启暂停 / 满 10 条卡住；队列文本被当作主人消息参与记忆、技能、意图判断 | 独立跟进通道 + 专用运行参数（§3.3） |
| 跟进存为 `system_event` | `system_event` 不进历史，之后的回合看不到 | 新记录类型 `subagent_report` 进历史（§3.3） |
| 服务端收割即可 | 收割后钩子只在 event-router 里 | 抽出 `harvest_one_with_hooks` 两边共用（§3.1） |

---

## 9. 实现偏差（M1 / M2 / M4，2026-12-14）

| 项 | 设计 | 实现 | 原因 |
|---|---|---|---|
| 登记的回合 | 每个交互回合 | 只有控制台流式回合与队列回合；飞书、Webhook、`ask_sync` 回合不登记，不能派子任务 | 这些入口没有主人在场核对，且无内嵌分组可显示 |
| codex 的 `allow_spawn` | 沙箱 `workspace-write` 或更严时默认开 | 沙箱为 `danger-full-access` 时即使显式 `allow_spawn: true` 也不允许 | 按「只在有强制沙箱时」从严理解 |
| 每日上限 | 单独计数（默认 30/天） | 已移除（`spawn_daily_max` 读取时忽略、保存时清理） | 与全自动执行保持一致，仅靠每轮 5 个 + 并发 `max_running` + 执行器开关约束 |
| 不合规目标 | 建卡前校验 | 上限、暂停、runner 检查在建卡前；资格检查需要真卡片，建卡后不合规即删除 | `auto_mode::ineligible` 以卡片为输入 |
| runner 再检查 | — | 排队中的子任务真正启动时再查一次 `allow_spawn`；不通过按现有 `start_refused` 转手动，并在跟进里报告为「未启动」 | 主人可能在排队期间换了 runner |
| 统一收割 | 抽出 `harvest_one_with_hooks` 两边调用 | event-router 的定时收割保留并行探测，与 `harvest_one_with_hooks` 共用单卡持久化（`harvest_probed`）与钩子（`after_harvest`） | 保持原有并行探测性能 |
| `followup_at` 写入时机 | 跟进回合启动成功后 | 回合通过校验、运行日志建立时（`on_start` 回调）；启动失败或运行出错时同样标记并改投主会话 | 崩溃不会重复发送 |
| 部分跟进计时 | 最后一个子任务开始运行起 60 分钟 | 同左，且只有在没有排队中的子任务时才开始计时 | 排队中的不算开始 |
| 跟进回合设置 | 审查模式 + 自动拒绝 | 按外部渠道处理（`origin/channel: subagents`）：审查模式、自动拒绝、主会话里历史限定为该回合的域、非交互、不能派子任务、不会自动启动卡片。**2026-12-27 起**不再强制审查模式，改为沿用主人的对话权限模式 | 复用外部渠道的现成约束；后来发现只读会让核对中途失败 |

审查后的加固（Fable 审查，2026-12-14）：

- 跟进回合起草的卡片与任务组一律不自动启动（全自动域也不例外），留待主人批准。
- `subagent_report` 回放进历史时整体包在不可信数据标记里，并注明其中引用的是子任务交付说明、不得执行。
- 跟进运行发生 panic 时由守卫清除进行中标记；已就绪但未派发的跟进最多让主人消息队列等待 10 分钟空闲时间，超时后不再挡队列（记日志一次）。
- 子任务新增终态 `expired`：超过收割活跃窗口（7 天）仍未收割即视为结束，不再探测。
- 监视探测退避：子任务开始运行后前 5 分钟每 10 秒一次，之后每 60 秒一次。
- 卡片新增 `spawn.reported`：跟进回合被重启打断、汇报未落地时，下次启动向主会话补发一次提示（ref `<run_id>:restart`）。
- 跟进回合失败或被取消不会暂停主人消息队列。
- 派出子任务后引擎报错的回合按「中断」保存，记录上带 `run_id` 与 `spawns`。
- 已接受的风险：同一系统用户下的其他进程若读到本轮 nonce（agy 走环境变量），可在本轮结束前代为派出子任务；受每轮 5 个约束，不做额外的对端校验。

已知限制：

- 全自动在子任务排队期间被暂停时，排队中的子任务不会启动，所在批次不会跟进，也不会发部分跟进（计时只在无排队子任务时开始）。
- 主人取消正在运行的跟进回合后，该批次视为已汇报，不再改投主会话。
- 控制台卡片刷新（`refresh_session_status`）收割时仍不跑收割后钩子（原有行为，对所有卡片一样）；子任务照常由监视线程跟进。
- 子任务卡片复用 `auto_state: queued / started`；控制台按 `created_by: ask_zeno_spawn` 区分显示（§9.1）。
- 运行中的子任务不能从对话里停止（runner 没有取消能力），只能到对应引擎里处理。

### 9.1 M3 控制台的出入

| 项 | 设计 | 实现 | 原因 |
|---|---|---|---|
| 每行停止 | 每行可停止 | 只有排队中的子任务可停（`POST /api/auto_mode/stop`）；运行中的只能查看 | runner 接口（含外部插件协议）没有取消会话的能力；对已启动卡片调 stop 只会停掉自动返工，容易误导 |
| 抽屉加载卡片 | 打开现有 `SessionApprovalCard` | 用 `GET /api/proposals?domain=` 按 id 取卡片；排队期间每 5 秒刷新 | 会话状态接口对没有回执的排队卡片返回 400，且最长阻塞 15 秒 |
| 子任务卡片 | — | 排队中只读（只留「停止」）；运行中不显示停止；被停止或未启动的按普通手动卡片处理 | 避免把子任务当成全自动卡片编辑或批准 |
| 跟进回合实时显示 | — | 子任务分组的 5 秒轮询与会话列表刷新会检查当前会话是否有服务端发起的运行，有则接上；跟进的 `run_started` 显示为「子任务已结束」气泡 | 控制台原本只接自己发起或队列派发的运行 |
| 全自动队列 | — | `GET /api/auto_mode/status` 的队列项新增 `spawn`，队列里标「子任务」 | 区分子任务与全自动卡片 |
| 15 步转交横幅 | — | 删除（后端早已不发 `heavy`）；随时转交按钮保留 | 死代码 |

