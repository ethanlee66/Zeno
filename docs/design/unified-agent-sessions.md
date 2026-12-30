# Zeno 统一无模式 Agent 会话设计（Unified Mode-less Agent Sessions）

> **English summary:** Unifies Zeno's two parallel conversational stacks — *Todo ADE Workbench* (`proposals.rs` + `runners/`) and *Ask Zeno* (`chat.rs` + `brain/providers/`) — into a single mode-less `AgentSession` runtime backed by pluggable `TaskRunner` adapters (`agy`, `codex`, `claude`, `opencode`, `external:*`, plus an embedded `fast` adapter). Eliminates the manual "Lightweight Chat vs. Repository Worktree" mode switch by mounting scoped repositories read-through by default, pre-granting a per-session worktree slot, and providing `zeno_prepare_worktree` so agents read code with zero git overhead and seamlessly check out an isolated branch to edit code and run tests within the same turn without breaking native `--resume`. The document below is in Chinese.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> **部分内容已被 [zeno-dispatcher.md](zeno-dispatcher.md) 取代（2026-12-26）**：任务卡片、转任务会话与派发子任务改为子话题和「转到后台」；排队、插话与续接也适用于没有待办的会话。统一会话内核仍然有效。
>
> 状态：**Phase 1–4 已实现（2026-12-20）**。
> 依据：主人 2026-12-19 四项拍板决策（§0.2）；现有实现 `backend/src/engines/runners/`、`backend/src/work/proposals.rs`、`backend/src/ask/chat.rs`、`backend/src/tools/mcp/`、`backend/src/work/worktrees.rs`、`backend/src/work/reclaim.rs`；关联设计 [coding-runners.md](coding-runners.md)、[chat-subagents.md](chat-subagents.md)、[coding-loop.md](coding-loop.md)。
> 本文件不含凭据或个人数据；示例均为占位。

---

## 0. 背景、痛点与已拍板决策

### 0.1 为什么要统一并去模式化

Zeno 演进至今同时存在两套交互会话体系：

1. **问 Zeno（`chat.rs` + `brain/providers/`）**：早期按无状态聊天框设计（`--no-session-persistence` + 8,000 字滑动历史裁剪），虽然支持绑定 `todo_id` 和通过 `zeno_spawn_agent` 派子任务，但禁用了 `codex` / `opencode` / `external`，且把 `agy` 锁为只读禁命令。
2. **Todo 工作台 ADE（`proposals.rs` + `runners/`）**：基于 `TaskRunner` 原生多轮会话（`--resume`），但为了兼顾“只聊两句不建分支”，在 UI 上划分了「轻量对话（`session_dir`）」与「代码仓库（`worktree`）」两种模式。默认 `session_dir` 是隔离空目录，未挂载当前域的代码仓，导致用户想查/改代码必须手工切换模式重开会话，且每次轻量聊天都在后台伪造一张自动批准的空 `ActionProposal`。

现代通用 Agent（`agy`、`codex`、`claude`、`opencode`、`external:*`）本身就能在同一个会话内完成**查消息、写草稿、读代码定位、拉分支改代码跑测试**。人为拆分双内核与多模式既造成约 18,000 行前后端代码高度重复，也割裂了使用体验。

### 0.2 已拍板决策（2026-12-19）

| # | 决策项 | 拍板结论 |
|---|---|---|
| 1 | **改代码目录与隔离策略** | **默认只读直通原仓库 + 按需懒创建 Worktree**：会话启动 0 Git 开销，自动挂载作用域内登记仓库的只读权限，并预授权会话专属 Worktree 读写槽位；Agent 需改代码时调用 `zeno_prepare_worktree` 在同回合内拉出隔离分支修改，自动激活 Diff / `verify` / `merge_watch` / `reclaim`。同时支持在 `config/projects.yaml` 为个别目录配置 `edit_mode: direct` 直接开放原目录读写。 |
| 2 | **Fast Brain 收敛方式** | **封装为内置轻量 `fast` Runner 适配器**，纳入统一引擎列表兜底，不再为其单独维护 `chat.rs` 对话栈。 |
| 3 | **全局与单域默认权限水位** | **工作区沙箱内免弹窗直跑**：问 Zeno 与 Todo 工作台默认均在授权工作区内免弹窗执行（硬性锁死 `chat_secret_paths` 密钥路径、Zeno 核心控制文件与未授权目录）；仅在 `claude` 显式开启「逐项审查」档时对越界操作弹交互审批卡。 |
| 4 | **运行中回车发消息行为** | 支持 stdin `live_steer` 的执行器走实时插话；不支持实时插话的执行器（如 `agy`）默认按 `Enter` **加入服务端队列**（当前回合结束后自动 `--resume` 续跑），`⌘/Ctrl + Enter`（或点击中断发送按钮）为**中断当前回合并立即发送**。 |

---

## 1. 目标架构

```mermaid
flowchart TB
    subgraph Surfaces["统一前端交互层 web/src/components/session/"]
        TodoUI["Todo 工作台内联会话<br/>Scope::Todo (单域硬绑定 + todo_id)"]
        AskUI["问 Zeno（主会话 / 多话题）<br/>Scope::Topic (全局或聚焦域)"]
        ExtEntry["飞书机器人 / Webhook / 自动任务卡<br/>Scope::External / Scope::TaskCard"]
    end

    subgraph Runtime["统一会话内核 backend/src/work/sessions/"]
        Mgr["SessionManager<br/>生命周期 / 原生续接 (--resume) / 跨引擎切换"]
        Queue["TurnScheduler & SteerPipe<br/>服务端排队 / stdin 实时插话 / 中断续发"]
        Stream["UnifiedEventStream<br/>增量文本 + 工具步骤 + Worktree/草稿事件 SSE"]
        Scope["ScopePolicy & WorkspaceMount<br/>域隔离 MCP 绑定 + 代码仓只读直通 + Worktree 读写槽位"]
        Mgr --> Queue --> Stream
        Mgr --> Scope
    end

    subgraph Runners["可插拔执行器 backend/src/engines/runners/"]
        Agy["agy"]
        Codex["codex"]
        Claude["claude"]
        OpenCode["opencode"]
        External["external:* (外部执行器插件)"]
        Fast["fast (纯 API 轻量 Runner)"]
    end

    subgraph Loop["按需激活的编码闭环"]
        PrepWT["MCP: zeno_prepare_worktree"]
        Verify["verify 质量门禁 & Diff 快照"]
        Watch["merge_watch 合入监听 & reclaim 回收"]
        PrepWT --> Verify --> Watch
    end

    TodoUI --> Mgr
    AskUI --> Mgr
    ExtEntry --> Mgr
    Scope --> Runners
    Runners --> PrepWT
```

---

## 2. 无模式直接读/改代码机制

### 2.1 为什么会话 `cwd` 必须保持稳定

`claude --resume`、`codex exec resume`、`opencode --session` 等 CLI 原生续接机制均按首轮启动时的进程工作目录（`cwd`）索引本地会话记录。若中途切换进程 `cwd`，后续回合 `--resume` 会丢失原生句柄。

因此统一采用**「固定会话 `cwd` + 预授权目录挂载 + 独立记录 `worktree_path`」**：

1. **会话启动（0 Git 分支开销）**：
   - 进程 `cwd` 固定为 `<state_dir>/session-workspaces/<scope>/<session_id>/`。
   - 每次回合执行前确保会话专属空槽位目录 `<worktree_root>/<session_id>/` 存在；回合结束若未创建任何 Worktree，用非递归 `fs::remove_dir` 静默移除空目录，磁盘不留空壳，亦不触发 `worktrees::blockers::strays` 误报。
2. **分执行器沙箱挂载矩阵**：
   - **本域直改目录（`edit_mode: direct` 或非 Git 本地目录）**：授予完整读写权限。
   - **本域常规 Git 代码仓 `<repo>`**：
     - `agy`：`permissions.allow` 注入 `read_file(<repo>)`，并对 `<repo>/.git`（及 `commondir`）注入 `read_file` + `write_file` 与 `--add-dir`（使槽位内 Worktree 可正常提交 Git 对象，同时禁止直接 `write_file` 污染主检出工作树）。
     - `claude`：`--add-dir <repo>` 开放免审批 `Read/Glob/Grep`，同时在 `--settings` 的 `permissions.deny` 中写入 `Edit(<repo>/**)` 与 `Write(<repo>/**)` 保护主检出工作树；`--add-dir <wt_slot>` 开放槽位完整读写。
     - `codex`：`workspace-write` 沙箱天然允许只读访问本机授权仓库；通过 `--add-dir <wt_slot>` 与 `--add-dir <repo>/.git`（`resume` 回合同步注入 `-c sandbox_workspace_write.writable_roots=[...]`）开放槽位内 Worktree 读写与提交。
     - `opencode`：运行在会话目录并在提示词与 MCP 引导下通过 `zeno_prepare_worktree` 进入隔离分支修改。
   - **安全围栏不变**：`chat_secret_paths` 密钥路径与（当会话在外部运行时的）Zeno 数据根目录始终硬性 `deny`。
3. **`zeno_prepare_worktree` 同回合懒挂载**：
   - `zeno-mcp` 通过 `ZENO_BIND_DOMAIN`、`ZENO_BIND_SESSION_ID`、`ZENO_BIND_PROPOSAL_ID` 绑定到当前运行会话。
   - Agent 调用 `zeno_prepare_worktree(repo, branch?, base_ref?)` 时：
     - 严格按绑定域校验 `projects::resolve_allowed_repo`，拒绝任何跨域路径；
     - 若仓库标记为 `edit_mode: direct` 或非 Git 目录，直接返回 `{ mode: "direct", workspace_path: repo.path }`；
     - 若本会话已为该仓库挂载 Worktree，幂等返回已有 `{ mode: "worktree", worktree_path, branch }`；
     - 否则在 `<worktree_root>/<session_id>/<branch-slug>-<short-id>` 下创建 Git Worktree，原子回写 `ManagedSessionMeta` 与关联回执（`repo_path`、`worktree_path`、`branch`、`base_ref`、`base_sha`），并写入实时 `SessionEvent`。
   - Agent 无需重启，在**当前回合**内即可 `cd` / 读写返回的 `worktree_path` 改代码、跑测试并提交；回合收割时自动衔接 Diff、`verify`、`merge_watch` 与 `reclaim`（2 层目录 `<worktree_root>/<session_id>/<wt_dir>` 与现有 `worktrees::inventory` 完全兼容）。

---

## 3. 统一会话模型与 Scope 策略

| 维度 | `Scope::Todo`（待办工作台） | `Scope::Topic`（问 Zeno 主会话/话题） | `Scope::TaskCard`（分拣卡片/子任务） |
| :--- | :--- | :--- | :--- |
| **域安全边界** | **单域硬锁定**（`--bind-domain <d>`） | `all`（跨域只读，对外产物按目标域隔离）或聚焦单域 | **单域硬锁定** |
| **可见仓库** | 本域登记仓库 + 按需 Worktree | 全局登记仓库 + 按需 Worktree | 目标仓库 Worktree / `session_dir` |
| **专属工具** | `zeno_save_todo_draft`、`zeno_prepare_worktree` | `zeno_draft_reply`、`zeno_propose_memory`、`zeno_save_note`、`zeno_spawn_agent`、`zeno_prepare_worktree` | `zeno_prepare_worktree`、`zeno_attach_artifact` |
| **结算行为** | 提取实质结论回写 `todos/*.md` 工作台进展行 + 刷新草稿区 | 写入 `state/chat_actions.log`；主会话超长滚动归档 | 归档 `DELIVERY.md` + 触发父会话 `chat_followup` |

---

## 4. 四阶段实施路线

1. **Phase 1（Todo 工作台无模式化与同回合直改代码）**：落地 `projects.yaml` `edit_mode`、四执行器本域代码仓只读直通与 `<worktree_root>/<session_id>` 槽位预授权、`zeno_prepare_worktree` MCP 工具与回执实时绑定、以及 `TodoAdeComposer` 去模式化交互。
2. **Phase 2（统一后端 `AgentSession` 存储、队列与 `fast` Runner）**：新增 `backend/src/work/sessions/`，下沉服务端消息队列（默认回车入队）、实时 Steer 与权限通道，封装 `fast` Runner，解除 Todo 会话对空壳 `ActionProposal` 的依赖。
3. **Phase 3（统一前端 `<ZenoSessionThread />`）**：合并 `useAskZeno.ts` 与 `useSessionDetailStream.ts` + `TodoAdeTimeline.tsx`，统一 SSE 事件帧、附件管线与消息排队/插话交互。
4. **Phase 4（问 Zeno / 飞书 / Webhook / 子任务全面切入并退役 `chat.rs`）**：将 `AskZenoWorkspace`、`feishu_bot.rs`、`hooks.rs`、`chat_followup.rs`、`search.rs` 切换至 `sessions/`，兼容迁移历史 `state/chat_sessions/` 并清理旧无状态聊天栈。
