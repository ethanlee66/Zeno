# Zeno 可插拔任务执行器设计（Pluggable Coding & Task Runners v1）

> **English summary:** Decouples Zeno's task-session orchestration (approval cards, per-session workspaces, task groups, verification-first coding loop, worktree inventory & reclaim) from any single coding agent. Introduces a narrow `TaskRunner` trait with explicit capability negotiation, a Zeno-managed `WorktreeManager` + `ManagedCliHost` for standalone CLI agents, built-in adapters for **Codex CLI (`codex`)**, **OpenCode (`opencode`)**, and **Antigravity CLI (`agy`)** (using strictly official CLI flags & session-scoped sandbox settings), plus a language-agnostic **External Runner Protocol (`zeno-runner-v1`)** so users can plug in any custom agent or orchestrator without recompiling Zeno. The document below is in Chinese.

> 状态：设计稿（2026-12-12），按 Phase 1 → Phase 4 实施。
> 依据：现有实现 `backend/src/proposals.rs`、`backend/src/task_session.rs`、`backend/src/verify/`、`backend/src/worktrees.rs`、`backend/src/reclaim.rs`、`backend/src/brain/providers.rs`；关联设计 [task-sessions.md](task-sessions.md)、[coding-loop.md](coding-loop.md)。
> 本文件不含凭据或个人数据；示例均为占位。

---

## 0. 背景、目标与已确认决策

### 0.1 为什么必须做成可插拔执行器

不同开发者日常使用的 Coding Agent 并不一致（Codex CLI、OpenCode、Antigravity CLI、自研或团队内部编排器等）。Zeno 的核心价值在于**上层编排与治理**：

- 多渠道只读采集 + 域隔离 + 待办分拣；
- 人在回路审批卡片 + 全自动并发调度；
- 独立会话目录与输入/交付物归档（`inputs/` → `deliverables/` + `DELIVERY.md`）；
- 验证优先编码闭环（Git Diff 快照、Quality Gates、只读 Reviewer、两阶段方案审批、返工、合入监听）；
- Worktree 盘点与安全回收。

上述上层能力本质上只依赖底层执行器提供 **7 个窄原语**（可用性探测、模型目录、启动会话、轮询状态、发送跟进消息、可选外部打开、可选 worktree 根声明）。将执行器抽象为统一插槽后，上层无需关心底下跑的是哪家 Agent。

### 0.2 已拍板范围

| # | 决策项 | 拍板结论 |
|---|---|---|
| 1 | 公开版首批内置执行器 | **`codex`（Codex CLI）**、**`opencode`（OpenCode）**、**`agy`（Antigravity CLI，严格按官方允许的方式调用）**、**`external`（外部可执行插件协议 `zeno-runner-v1`）** |
| 2 | 非内置 / 私有编排器接入方式 | 一律通过 `zeno-runner-v1` 外部插件协议接入，主程序与公开版源码完全不耦合具体第三方私有编排器 |
| 3 | 公开版干净度原则 | 公开版核心代码、配置模板、API 路由、MCP 工具、前端组件与文档统一使用中立的 **Task Session / Runner** 命名，不保留第三方特定品牌兼容别名 |

---

## 1. 总体分层架构

```mermaid
flowchart TB
    subgraph Core["Zeno 通用编排层（与具体 Agent 无关）"]
        Entry["Web 控制台 / 飞书卡片 / 问 Zeno / MCP"]
        Orch["proposals.rs（审批状态机）<br/>task_session.rs（工作区与交付物）<br/>task_groups.rs / task_models.rs / auto_mode.rs"]
        Loop["verify/*（验证优先编码闭环）<br/>merge_watch.rs / worktrees.rs / reclaim.rs"]
        Entry --> Orch --> Loop
    end

    subgraph Runners["backend/src/runners/（可插拔执行器运行时）"]
        Reg["RunnerRegistry（按 runner_id 路由）"]
        Trait["TaskRunner Trait + RunnerCapabilities"]
        WT["WorktreeManager<br/>（Zeno 自管 git worktree）"]
        Host["ManagedCliHost<br/>（后台进程托管、日志、状态持久化）"]
        Reg --> Trait
        Trait --> WT
        Trait --> Host
    end

    subgraph Builtin["公开版内置 Adapters"]
        Codex["codex<br/>codex exec --json / resume"]
        OpenCode["opencode<br/>opencode run --format json / --session"]
        Agy["agy<br/>agy stream-json / --settings / --resume"]
        Ext["external:*<br/>zeno-runner-v1 JSON 子命令协议"]
    end

    Orch --> Reg
    Loop --> Reg
    Trait --> Builtin
```

### 关键设计原则

1. **按 `runner_id` 持久化路由**：每张已执行卡片的回执（`SessionExecutionReceipt`）持久化 `runner_id` 与 `runner_session_id`。即使用户之后切换了默认执行器，旧会话的状态轮询、收获、两阶段审批、返工派发和 worktree 回收仍会精准路由到当初启动它的执行器。
2. **能力协商与优雅降级**：不同执行器的能力集合不同（是否自管 worktree、是否支持多轮续接、是否能动态枚举模型、是否支持外部桌面端打开）。上层通过 `RunnerCapabilities` 动态决定 UI 按钮与闭环策略，绝不假设所有执行器能力一致。
3. **标准化状态快照**：上层不再解析任何执行器的原始 JSON 格式；所有适配器都把底层输出归一化为 `SessionSnapshot`，`replied_after_nonce` 与终态判定全部在通用层基于标准化结构执行。
4. **安全底线不松动**：
   - 批准卡片仍是唯一启动关口；
   - 禁止经由 shell 拼接命令（全部 `Command::new` 直接传参）；
   - 统一剥离宿主管控环境变量与敏感变量，并在出站 Prompt / 入站回复处复用 `providers::redact_secrets` 脱敏；
   - `session_id` / `git_ref` / `model` / `option` 全部在通用层做严格白名单校验。

---

## 2. 核心 Trait 与数据结构（`backend/src/runners/`）

### 2.1 目录规划

```text
backend/src/runners/
├── mod.rs           # Trait、统一模型（StartSessionRequest / SessionSnapshot / ModelCatalog）、token 校验
├── registry.rs      # RunnerRegistry：加载内置 + external 插件，按 runner_id 解析与路由
├── worktree_mgr.rs  # Zeno 自管 git worktree（create / locate / root）
├── managed_cli.rs   # 通用异步进程托管器（detached worker、PID 存活检测、session JSON 持久化、日志）
├── codex.rs         # Codex CLI 适配器
├── opencode.rs      # OpenCode CLI 适配器
├── agy.rs           # Antigravity CLI 适配器（严格官方参数与会话级 --settings 沙箱）
├── external.rs      # zeno-runner-v1 外部可执行插件适配器
├── package.rs       # 插件包安装、升级与卸载（§5.4；校验与解包在 backend/src/plugin_package.rs）
└── tests.rs         # 协议契约测试、Mock CLI 端到端测试、安全校验测试
```

### 2.2 能力声明与数据契约

```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunnerCapabilities {
    pub id: String,                     // "codex" | "opencode" | "agy" | "external:<name>"
    pub label: String,                  // 人类可读名称
    pub manages_worktree: bool,         // false => Zeno WorktreeManager 创建；true => 执行器自管
    pub supports_followup: bool,        // 是否支持同会话续接（返工 / 两阶段批复）
    pub supports_design_mode: bool,     // 是否支持只读/规划阶段约束（如 agy --mode plan）
    pub supports_model_catalog: bool,   // 是否可枚举模型列表
    pub supports_open_external: bool,   // 是否支持在外部桌面端打开
    pub worktree_root: Option<PathBuf>, // 若自管 worktree，声明其根目录供盘点与回收
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartSessionRequest {
    pub workspace_path: String,          // 最终工作目录（repo / Zeno worktree / session_dir）
    pub repo_path: Option<String>,       // 原始仓库路径（当 manages_worktree == true 时由执行器使用）
    pub project_title: Option<String>,
    pub title: String,
    pub prompt: String,
    pub workspace_kind: String,          // "worktree" | "repo" | "session_dir"
    pub design_only: bool,               // 两阶段方案期：优先走只读/规划模式
    pub use_worktree: bool,
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,        // 多 provider 执行器内的子 provider（可选）
    pub model: Option<String>,
    #[serde(default)]
    pub model_options: BTreeMap<String, String>,
    pub open_app: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartSessionResult {
    pub runner_id: String,
    pub session_id: String,              // 供后续 poll/send/open 使用的稳定 ID
    pub title: String,
    pub link: Option<String>,
    pub worktree_path: Option<String>,   // 实际落盘的 worktree 绝对路径（便于 verify & reclaim 精确绑定）
    pub base_ref: Option<String>,
    pub branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub app_opened: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Running,
    Idle,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionMessage {
    pub role: String,                    // "user" | "assistant" | "system"
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub state: SessionState,
    pub updated_at: Option<String>,
    pub messages: Vec<SessionMessage>,   // 最近 N 条消息（按时间正序）
    pub link: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub branch: Option<String>,
    pub worktree_path: Option<String>,
}
```

### 2.3 `TaskRunner` Trait

```rust
pub trait TaskRunner: Send + Sync {
    fn id(&self) -> &str;
    fn capabilities(&self, root: &Path) -> RunnerCapabilities;
    fn is_available(&self, root: &Path) -> Result<()>;
    fn list_models(&self, root: &Path) -> ModelCatalog;

    fn start_session(&self, root: &Path, req: &StartSessionRequest) -> Result<StartSessionResult>;
    fn poll_status(&self, root: &Path, session_id: &str, messages: usize, timeout_secs: f64) -> Result<SessionSnapshot>;
    fn send_followup(&self, root: &Path, session_id: &str, message: &str) -> Result<Value>;
    fn open_external(&self, root: &Path, session_id: &str, workspace_path: &Path) -> Result<Value>;
}
```

通用工具（留在 `runners/mod.rs`）：
- `is_active(&SessionSnapshot) -> bool`：`snapshot.state == SessionState::Running`
- `replied_after_nonce(&SessionSnapshot, nonce, sent_at) -> bool`：完全基于标准化 `snapshot.messages` 判定，所有内置/外部 Runner 自动获得返工/方案批复回执检测能力。
- `valid_session_id` / `valid_git_ref` / `valid_model_token` / `valid_option_token`：跨所有执行器共享。

---

## 3. 公共基础设施：`WorktreeManager` 与 `ManagedCliHost`

### 3.1 `WorktreeManager`（Zeno 自管 Git Worktree）

对于 `manages_worktree == false` 的内置 CLI（`codex` / `opencode` / `agy`），由 Zeno 统一管理 worktree，消除不同 CLI 各自目录风格不统一的问题：

- **存放根路径**：`<Zeno state dir>/worktrees/`（测试中在 `<root>/worktrees/`），目录结构 `<worktree_root>/<repo-slug>/<branch-slug>-<short-id>/`。
- **创建流程**：
  1. 校验 `base_ref` 与 `branch`（均过 `valid_git_ref`）；未指定 `branch` 时按标题生成安全分支名 `zeno/<slug>-<short-id>`；
  2. 执行 `git -C <repo_path> worktree add -b <branch> <target_dir> <base_ref>`（复用 `merge_watch::git_env` 安全环境，防止触发恶意 git hook/pager）；
  3. 创建成功即把 `worktree_path`、`branch`、`base_ref` 写入 `StartSessionResult` 与回执。
- **盘点与回收**：
  - `backend/src/worktrees.rs` 与 `backend/src/reclaim.rs` 不再硬编码单一路径，而是从 `RunnerRegistry::all_worktree_roots(root)` 收集所有托管根目录（始终包含 Zeno 自管目录，以及任何声明了 `worktree_root` 的外部插件目录）。

### 3.2 `ManagedCliHost`（通用后台 CLI 会话托管）

单进程 CLI 在执行复杂任务时可能运行数分钟，绝不能阻塞 HTTP 审批请求。`ManagedCliHost` 为 `codex` / `opencode` / `agy` 提供一致的异步生命周期管理：

- **持久化目录**：`<ZENO_ROOT>/state/runner_sessions/<session_id>/`
  - `meta.json`：`runner_id`、`workspace_path`、`native_session_id`（CLI 自身会话 ID，供 resume）、`state`、`active_pid`、`turn_count`、`started_at`、`updated_at`、`error`、`model`、`provider`
  - `messages.jsonl`：每轮标准化 `{ role, text, ts }` 记录（Prompt 写入时即落盘 `user` 消息，进程结束解析结果后追加 `assistant` 消息）
  - `turns/turn-<n>.prompt`、`turns/turn-<n>.stdout.log`、`turns/turn-<n>.stderr.log`
- **后台执行机制**：
  - `start_session` / `send_followup` 写好 `meta.json`、落盘本轮 Prompt 与 `user` 消息，然后通过脱离父进程的 `zeno-event-router --mode runner-worker --root <root> --session <session_id>`（与 `verify-worker` 完全一致的模式！）在后台拉起具体 CLI 子进程；
  - `runner-worker` 监控子进程输出，解析出 `native_session_id` 后立刻回写 `meta.json`；进程退出时解析最终 assistant 回复、脱敏、追加到 `messages.jsonl`，并将 `state` 更新为 `Completed` 或 `Failed`；
  - `poll_status` 直接读 `meta.json` + 检查 `active_pid` 存活（`kill(pid, 0)`，若 `state == Running` 但进程已异常消失则标记为 `Failed`，fail-closed 永不永久卡死）+ 返回末尾 `N` 条 `messages`。
- **并发与锁**：每个 `session_id` 独立文件锁（`meta.lock`），`send_followup` 在 `state == Running` 时直接拒绝（409），避免同一工作区并发写入冲突。

---

## 4. 公开版内置执行器详细规格

### 4.1 Codex CLI（`id = "codex"`）

| 能力 | 值 / 方式 |
|---|---|
| `manages_worktree` | `false`（由 Zeno `WorktreeManager` 创建并通过 `-C <workspace_path>` 传入） |
| `supports_followup` | `true`（原生 `codex exec resume <thread_id>`） |
| `supports_design_mode` | `true`（方案期使用 `-s read-only`） |
| `supports_model_catalog` | `true`（读取 `~/.codex/models_cache.json` + `config/runtime.json` 覆盖） |
| `supports_open_external` | `false` |

- **首次启动命令**（Prompt 通过 stdin 传入 `-`）：
  ```text
  codex exec --json -C <workspace_path>
    -s <read-only | workspace-write>
    [--approve-for-me]                     # 非 design_only 且工作区执行模式时启用 workspace-write 自动审批
    [-m <model>]
    [-c model_reasoning_effort=<effort>]   # effort 映射与 brain/providers.rs 一致（max -> xhigh）
    [--skip-git-repo-check]                # workspace_kind == "session_dir" 时必须附加
    -
  ```
  - **关键区别**：不同于 `brain::oneshot` 的 `--ephemeral`，任务会话**故意不传 `--ephemeral`**，以便 Codex 持久化会话供后续 `codex exec resume` 使用。
  - 从 JSONL 事件流提取：`thread.started` → `thread_id`（存为 `native_session_id`）；`item.completed` → 最新回复文本。
- **跟进 / 返工命令**（Prompt 通过 stdin 传入 `-`）：
  ```text
  codex exec resume <native_session_id> --json [-m <model>] -
  ```
  工作目录设为 `<workspace_path>`。

### 4.2 OpenCode CLI（`id = "opencode"`）

| 能力 | 值 / 方式 |
|---|---|
| `manages_worktree` | `false`（由 Zeno `WorktreeManager` 创建并通过 `--dir <workspace_path>` 传入） |
| `supports_followup` | `true`（原生 `--session <session_id>`） |
| `supports_design_mode` | `false`（通过 Prompt 约束只输出方案，不依赖专属 CLI flag） |
| `supports_model_catalog` | `true`（调用 `opencode models`，按行解析 `provider/model`，内存 TTL 缓存 5 分钟） |
| `supports_open_external` | `false` |

- **首次启动命令**：
  ```text
  opencode run --format json --dir <workspace_path> --title <title>
    [-m <provider/model>]
    [--variant <effort>]
    [--auto]                               # 仅在用户于 runner 配置显式允许 auto_approve 时附加；默认遵循用户本地 opencode 权限配置
    <prompt>                               # 过长时写入临时文件并用 -f 附带或短指令引用，避开 ARG_MAX
  ```
  - 从 `--format json` 事件流解析 `sessionID`（存为 `native_session_id`）及最终助手文本块。
- **跟进 / 返工命令**：
  ```text
  opencode run --format json --dir <workspace_path> --session <native_session_id>
    [-m <provider/model>] [--variant <effort>] [--auto] <message>
  ```

### 4.3 Antigravity CLI（`id = "agy"`）—— 严格遵循官方允许方式

> **核心原则**：全部使用 `agy --help` 与官方文档声明的公开 CLI 参数及会话级 `--settings`；**绝不使用 `--dangerously-skip-permissions`**，**绝不修改用户全局 `~/.gemini/antigravity-cli/settings.json`**，**绝不探测或绕过任何内部/未公开服务**。

| 能力 | 值 / 方式 |
|---|---|
| `manages_worktree` | `false`（由 Zeno `WorktreeManager` 创建并作为子进程 `cwd`） |
| `supports_followup` | `true`（官方 `--resume <conversation_id>`） |
| `supports_design_mode` | `true`（官方 `--mode plan` + 会话级只读 `--settings`） |
| `supports_model_catalog` | `true`（优先调用官方 `agy models` 带缓存；未登录或不可用时平滑回退到静态已知目录 + `runtime.json` 配置） |
| `supports_open_external` | `false` |

- **首次启动命令**（复用 `brain/providers.rs` 已验证的官方 `stream-json` 协议，Prompt 以单行 NDJSON `{"event":"user","message":{"content":...}}` 经 stdin 送入）：
  ```text
  agy
    --input-format stream-json
    --output-format stream-json
    --disable-slash-commands
    --print-timeout 0s
    --sandbox
    --mode <plan | accept-edits>           # design_only => plan；正常任务 => accept-edits（可通过配置选 auto）
    --settings <session_settings.json>     # 临时会话级设置文件，退出即清理
    [--model <model>]
    [--effort <effort>]
  ```
- **会话级 `--settings` 权限边界（官方支持机制）**：
  - **方案期（`design_only == true`）**：
    - `toolPermission: "request-review"`；
    - `permissions.allow`: `["read_file(<workspace_path>)"]`；
    - `permissions.deny`: `["command(*)", "write_file(*)", "execute_url(*)", "download_url(*)"]` + 敏感路径（`~/.ssh/**`、`~/.aws/**`、`**/.env`、`ZENO_ROOT` 等）。
  - **执行期（`design_only == false`）**：
    - `toolPermission: "proceed-in-sandbox"`、`enableTerminalSandbox: true`；
    - `permissions.allow`: `["read_file(<workspace_path>)", "write_file(<workspace_path>)"]`；
    - `permissions.deny`: 敏感密钥路径（复用 `providers::chat_secret_paths(root)`）+ Zeno 数据目录根路径（防止任务会话越界读取其他域的收件箱/待办/记忆）。
- **官方会话 ID 提取与跟进**：
  - 从 `stream-json` 首包 `init` / `result` 事件中提取官方 `conversation_id`（存为 `native_session_id`），从 `result` 事件提取 `response` 文本。
  - **跟进 / 返工命令**：在相同参数基础上附加官方 `--resume <conversation_id>`，同样通过 `stream-json` stdin 发送下一轮消息。

---

## 5. 外部可执行插件协议（`zeno-runner-v1`）

任何希望接入其他 Coding Agent、IDE CLI、远程 Agent 或内部编排器的用户，都可以编写一个独立可执行文件实现 `zeno-runner-v1`，无需修改或重新编译 Zeno。

### 5.1 插件发现与注册

在 `config/runtime.json` 中统一配置（支持同时注册多个外部插件，并在控制台自由切换默认执行器）：

```json
{
  "task_runner": {
    "active": "codex",
    "runners": {
      "codex": { "binary": "", "sandbox": "workspace-write" },
      "opencode": { "binary": "", "auto_approve": false },
      "agy": { "binary": "", "mode": "accept-edits" }
    },
    "external": {
      "my-agent": {
        "command": "/abs/path/to/zeno-runner-my-agent",
        "args": [],
        "env": {}
      }
    }
  }
}
```

此外支持自动发现（只扫描无世界写权限的可执行文件）：`$ZENO_ROOT/runners/zeno-runner-*`（显式在 `runtime.json` 启用后才生效，默认不自动执行未确认脚本）。

### 5.2 子命令与 JSON 契约

Zeno 以 `Command::new(command)` 直接调用（不经过 shell），并附加环境变量 `ZENO_RUNNER_PROTOCOL=1`、`ZENO_ROOT=<root>`；所有错误通过非零退出码 + `stderr` 返回。

| 子命令 | stdin | stdout（JSON） | 超时 |
|---|---|---|---|
| `manifest` | 空 | `RunnerCapabilities`（另含 `protocol_version: 1`） | 5s |
| `models` | 空 | `{ "providers": [{ "id", "label", "models": [{ "id", "label", "option"? }] }], "default"?: { "provider", "model", "options" } }` | 10s |
| `start` | `StartSessionRequest` JSON | `StartSessionResult` JSON | 默认 120s（`task_runner.external.<name>.start_timeout_secs`，10–600） |
| `status <session_id> --messages <N>` | 空 | `SessionSnapshot` JSON | 15s（快速探活 6s） |
| `send <session_id>` | `{ "message": "..." }` | `{ "ok": true, "message_id"?: "..." }` | 25s |
| `open`（仅当 `supports_open_external: true`） | `{ "session_id": "...", "workspace_path": "..." }` | `{ "ok": true }` | 10s |

### 5.3 安全约束

1. **命令不可注入**：`command` 必须为绝对路径或受控 PATH 可执行文件，禁止经 `sh -c` 执行；`session_id`、`branch`、`base_ref`、`model` 传给插件前一律通过 Zeno 通用校验器。
2. **环境隔离**：复用 `STRIPPED_ENV` 剥离宿主 Agent 内部变量，仅透传显式允许的 `env`。
3. **脱敏边界**：Zeno 在写入 `start` / `send` 的 stdin 前强制 `redact_secrets`，并对插件返回的 `messages` 再次脱敏。

### 5.4 插件包安装

主人在「设置 → 任务会话」拖入 zip 即可安装。包格式与校验规则同 [collector-plugins.md](collector-plugins.md) §6（共用 `backend/src/plugin_package.rs`），差别是 `protocol` 为 `zeno-runner-v1`，没有 `channel`，`options` 不支持。

| 位置 | 内容 |
|---|---|
| `state/plugins/runners/<id>/<sha12>-<毫秒>/` | 程序；上一版本保留到下次安装，运行中的调用不受影响 |
| `state/plugins/runners/<id>/current.json` | 当前版本 |
| `state/plugins/runners/<id>/data/` | 插件自己的数据（`ZENO_PLUGIN_STATE_DIR`），升级保留，卸载删除 |
| `config/runtime.json` `task_runner.external.<id>` | `command: "plugin:<id>"`，运行时经 `current.json` 解析；配置里不出现路径，升级或控制台保存旧草稿都不会指错程序 |

- 安装：校验 → 解包到新目录 → 以合并后的 `args` / `env` 运行 `manifest`（10s，`protocol` 必须匹配，`id` 非空时须为 `<id>` 或 `external:<id>`）→ 切换 `current.json` → 写入配置。任何一步失败都恢复原状。
- 已有同 id 条目时只替换 `command` 与 `label`；新条目的 `allow_spawn` 为关。
- `task_runner.active` 为空时，先写入当前实际生效的执行器：未设置时会选中第一个可用的外部执行器，安装不应改变默认值。
- 卸载：当前默认执行器不能卸载；先删配置再删目录，目录删不掉时恢复配置，仍可再次卸载。

---

## 6. 标准接口与控制台契约

### 6.1 持久化数据与配置

| 位置 | 标准键 / 路径 | 说明 |
|---|---|---|
| `config/events.json` | `auto_session_proposals` | 后台分拣自动起草任务会话卡片配置 |
| `config/runtime.json` | `task_runner` | 当前激活执行器、内置 CLI 参数与 `external` 插件注册表（见 §5.1） |
| 卡片 `kind` | `task_session` | 通用任务会话审批卡片 |
| 回执字段 | `runner_id` / `session_id` / `session_status` / `worktree_path` | 持久化启动该会话的执行器 ID、会话 ID、归一化状态与工作树路径 |
| 临时工作区目录 | `<state_dir>/session-workspaces/` | 非 Git 任务的独立会话目录根路径 |
| 默认模型来源标记 | `runner_default` | 未显式指定模型时回落到执行器自身默认模型 |

### 6.2 HTTP API 与 MCP 工具

| 接口类型 | 路径 / 名称 | 说明 |
|---|---|---|
| GET / PUT | `/api/runners` | 读取/更新 `task_runner` 配置与实时可用性/能力探测；`runners[].package` 为 `null` 或 `{id, version, sha256, installed_at}`（文件丢失时后三项为空字符串） |
| POST | `/api/runners/plugin/inspect` | 请求体为 zip（`application/octet-stream`），只校验，不写入、不运行。返回 `package: {id, label, version, size, sha256}` 与 `installed: null \| {id, label, version, manual}`（同 id 的现有条目；手写命令 `manual: true`、`version: ""`） |
| POST | `/api/runners/plugin/install?sha256=<hex>` | 同一请求体；`sha256` 为主人确认的值。返回 `GET /api/runners` 的内容与 `installed_id` |
| POST | `/api/runners/plugin/uninstall` | `{"id": "<id>"}`，返回 `GET /api/runners` 的内容。拒绝时均为 `400`（过大为 `413`）与 `{ok: false, error}` |
| GET | `/api/runners/models` | 返回当前激活执行器（或指定 `runner`）的模型目录、能力位与任务类型默认预览 |
| GET | `/api/proposals/session/status` | 刷新指定任务会话的运行状态并按需收获交付物 |
| POST | `/api/proposals/session/draft` / `approve` / `reject` / `open` | 起草、批准启动、驳回或在外部桌面端打开任务会话 |
| GET | `/api/worktrees`、`/api/reclaim/log` | 跨所有已注册执行器的 Worktree 盘点与回收日志 |
| MCP 工具 | `zeno_propose_task_session` | 后台单域分拣起草待审批任务会话卡片 |

### 6.3 Web 控制台与文档

- 审批卡片与模型选择组件：`SessionApprovalCard.tsx`、`RunnerModelPicker.tsx`（均按当前执行器的 `RunnerCapabilities` 动态适配）。
- **设置 → 任务会话 / 执行器**：
  - 选择当前激活的 Runner（展示已检测到的 `codex` / `opencode` / `agy` 及已注册的 `external:*` 插件）；
  - 展示能力标签（Worktree、多轮返工、方案期只读、外部打开）与安装状态；
  - 卡片审批时按当前 Runner 动态加载模型列表，不支持外部打开时自动隐藏打开按钮。
- 用户文档：`docs/task-sessions.md`、`docs/zh-CN/task-sessions.md`、`docs/coding-runners.md`、`docs/zh-CN/coding-runners.md`（含 `zeno-runner-v1` 插件开发指南与示例脚本）。

---

## 7. 分阶段实施计划与验收标准

| 阶段 | 核心交付物 | 验收门禁 |
|---|---|---|
| **Phase 1：抽象 `runners/` 边界** | 新增 `backend/src/runners/{mod,registry,worktree_mgr,managed_cli}.rs`；将 `proposals.rs`、`verify/*`、`task_models.rs`、`reclaim.rs`、`worktrees.rs`、`auto_mode.rs` 全部改为调用 `runners::*`，`ExecutionReceipt` 增加 `runner_id` / `worktree_path` | 现有全部 `cargo test`、`cargo clippy -D warnings` 通过 |
| **Phase 2：公开版内置 Runners + 外部插件协议** | 实现 `codex.rs`、`opencode.rs`、`agy.rs`（严格官方参数与 `--settings` 沙箱）、`external.rs`（`zeno-runner-v1`）；补齐 Mock CLI 集成测试与协议契约测试 | 4 类 Runner 均通过 start / poll / followup / design_only / worktree / reclaim 自动化单测 |
| **Phase 3：全栈去特定品牌化与控制台接入** | 后端 API / MCP / 配置键 / Prompt 模板及快照测试、前端组件 / i18n / Runner 设置面板、中英文 README 与文档全面切换中立命名 | `cargo test`、`cargo clippy`、`pnpm build`、`pnpm test` 全绿 |
| **Phase 4：私有插件剥离与公开版导出守卫** | 私有编排器移出为独立外部插件并纳入 `.gitattributes` 私有块；`scripts/export_public.sh` 增加公开版零残留守卫；运行双版验证 | `scripts/verify_export.sh`（public）与 `scripts/verify_export.sh --edition private` 全部 PASS |
