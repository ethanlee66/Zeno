# Zeno 去域化与按需隔离工作区设计（Lightweight Workspaces & Implicit Outbound Firewall）

> **English summary:** Decouples Zeno's mandatory, upfront multi-domain architecture into **one zero-config unified personal pool (`default`, `isolation: normal`) plus optional isolated workspaces (`N >= 0`, `isolation: strict`)**. Data sources (connections) become first-class flat entities instead of nested children of domains; WeChat "buckets" are flattened into direct workspace routing rules; single-space installs hide all domain UI chrome; task execution automatically mounts workspace fences (`general personal memory + target workspace`) from the active todo/repo; and an in-place domain-merge tool collapses legacy non-sensitive life domains back into the unified personal pool without breaking existing storage or `~/ZenoData`. The document below is in Chinese.

> **2026-12-29：严格隔离已移除，工作区只表示归属。** 下文关于严格隔离工作区、域守卫（`domain_guard`）和话题绑定工作区的内容是历史记录。

> 状态：**设计方案稿（2026-12-20）**。
> 关联模块：`backend/src/base/config.rs`、`backend/src/setup/config_api.rs`、`backend/src/base/sources.rs`、`backend/src/setup/setup_tools.rs`、`backend/src/domain_guard.rs`、`backend/src/engines/brain/scope_paths.rs`、`backend/src/tools/mcp/binding.rs`、`backend/src/knowledge/memory/`、`backend/src/data/note_vaults.rs`、`web/src/domains.tsx`、`web/src/components/settings/`（`SourcesConfigPanel.tsx`、`WorkspacesConfigPanel.tsx`、`ConfigDraftProvider.tsx`）、`web/src/components/Onboarding.tsx`。
> 关联设计：[unified-agent-sessions.md](unified-agent-sessions.md)、[memory-system.md](memory-system.md)。
> 本文件不含任何凭据或个人数据；示例中的公司、项目与标签名均为虚构占位。

---

## 0. 背景、核心诊断与设计目标

### 0.1 为什么现有“域（Domain）”过重

在当前实现中，`Domain` 同时承担了 **5 种不同维度的职责**：UI 分类筛选器、物理文件分区（`todos/<id>.md` / `inbox/<id>/`）、采集器账号父容器（`sources.json`）、代码仓白名单（`projects.yaml`）以及进程级硬安全沙箱（`scope_paths.rs` + `domain_guard.rs`）。这在实践中带来两类明显摩擦：

1. **新用户零起步硬阻塞（上手门槛高）**：
   - `config/domains.json` 是全系统的前置准入证（`demo::is_first_run`、`Domains::load`、`zeno-sync`、`zeno-mcp` 在其缺失时均拒绝运行）。
   - 大多数单身份用户并没有“多套商业合规红线”，却在记下第一条待办、连接第一个信源之前，就被迫先理解并规划“一旦投入使用不可改名”的 `domain.id`、默认域、`isolation` 级别与微信分桶。
2. **重度多身份用户的日常割裂（万物皆须先分域）**：
   - 真正会造成严重事故的场景只有一个：**把主业（如 `Acme`）与副业（如 `Studio`）的敏感信息、专属记忆或代码，串进另一方的对外消息或代码仓库里**。
   - 但现有架构迫使用户把本来无需防火墙的日常切片（如个人、家庭、日常学习）也建成独立的“域”，且对话建域默认设为 `isolation: "strict"`（`setup_tools.rs`）：
     - **分类与纠错摩擦**：每条消息和手动待办都必须先归域，自动路由一旦分错域，跨文件移动和上下文关联都很别扭；
     - **思考与记忆割裂**：个人作息、沟通语气、通用工程规范在各域之间无法自然沉淀与复用，夜间整理（`memory-dream`）也按域各自为战；
     - **配置拓扑僵硬**：数据源深埋在“域编辑弹窗的子 Tab”里（除 `mail` 外每域每类信源仅限 1 个实例），微信多出一层冗余的 `会话 → Bucket → Domain` 概念，Obsidian 更是强制要求每个域绑定互不重叠的独立 Vault 目录。

### 0.2 核心设计原则

将架构从**「显性的全局强制分桶」**重构为**「默认互通主池 + 按需加墙的隔离工作区（隐性出口与挂载防火墙）」**：

| # | 原则 | 含义 |
|---|---|---|
| **P1** | **零配置单空间开箱即用** | 无需先创建 `domains.json` 即可完整使用待办、问 Zeno、信源接入与代码工作台；单空间下界面 100% 隐身所有“域/工作区”概念。 |
| **P2** | **数据源一级化，工作区退居为可选归属属性** | 用户按直觉直接添加飞书、GitHub、邮箱、微信连接；默认自动归入主池，仅在开启了隔离工作区时才暴露“归属工作区”选项，彻底消灭微信 `Bucket` 中间概念。 |
| **P3** | **只给敏感商业身份加墙，生活切片回归主池** | 个人、家庭、日常学习统一留在默认互通主池（用轻量 `#tag` 做列表筛选，不分拆记忆与上下文）；只有主业 `work`、副业 `side` 等有保密红线的身份才建为 `strict` 隔离工作区。 |
| **P4** | **平时按「事」走，不按「域」走** | 日常无需手动切域；点开待办或进入仓库干活时，由待办来源/目标仓库自动推导执行边界，挂载 `通用个人层 + 当前工作区专属层` 并屏蔽其他隔离工作区。 |
| **P5** | **对外结构解耦，对内存储内核平滑兼容** | 底层继续复用 `todos/<id>.md`、`inbox/<id>/`、`ZENO_BIND_DOMAIN` 与 `ScopePaths`（全仓 225+ 处引用零破坏），老用户 `~/ZenoData` 无感兼容并支持一键合并多余生活域。 |

---

## 1. 目标架构全景

```mermaid
flowchart TB
    subgraph Inputs["一级数据源连接（config/sources.json v2 · 扁平实例）"]
        C1["飞书 / 企微 / 钉钉连接<br/>workspace?: 'work' | null"]
        C2["GitHub / GitLab / CNB / 本地仓库<br/>workspace?: 'work' | 'side' | null"]
        C3["邮箱账号 & 微信关键词路由<br/>未命中隔离规则一律进默认主池"]
    end

    subgraph Spaces["空间与记忆分层（默认 N=0 个隔离工作区）"]
        Pool["默认个人主池（personal · isolation=normal）<br/>个人 + 家庭 + 日常待办（支持 #tag 轻筛选）<br/>通用个人记忆（SOUL.md / MEMORY.md / DECISIONS.md）"]
        W1["隔离工作区 A（如 work · isolation=strict）<br/>专属待办 · 专属收件箱 · 专属仓库 · 专属业务记忆"]
        W2["隔离工作区 B（如 side · isolation=strict）<br/>专属待办 · 专属收件箱 · 专属仓库 · 专属业务记忆"]
    end

    subgraph Runtime["按「事」自动定界的执行与出口防火墙"]
        Scope["TaskScopeResolver<br/>由 Todo 来源 / 目标仓库自动判定本次会话作用域"]
        Mount["挂载沙箱（ScopePaths + MCP Binding）<br/>隔离工作区会话 = 本区专属资产 + 通用个人记忆（只读）<br/>对其他 strict 工作区硬性 deny_read"]
        OutGuard["三个出口护栏<br/>1. 对外草稿/发消息禁引其他 strict 区标识<br/>2. 代码任务仅挂载本工作区仓库与 Worktree<br/>3. 沉淀通用个人记忆自动校验不含 strict 专有名词"]
        Scope --> Mount --> OutGuard
    end

    C1 & C2 & C3 --> Pool
    C1 & C2 --> W1
    C2 & C3 --> W2
    Pool -. "通用偏好 / 工程规范只读共享" .-> Mount
    W1 & W2 --> Scope
    Pool --> Scope
```

---

## 2. 配置与数据模型解耦设计

### 2.1 隐式默认主池与 `domains.json` 瘦身（`backend/src/base/config.rs`）

1. **缺失 `config/domains.json` 时的内置默认主池**：
   - `Domains::load(root)` 在 `config/domains.json` 不存在时**不再返回错误**，而是返回内置单空间注册表（根据 `runtime::locale(root)` 本地化显示名称）：
     ```json
     {
       "version": 1,
       "domains": [
         {
           "id": "personal",
           "label": "个人",
           "color": "#d97706",
           "inbox_dir": "inbox/personal",
           "isolation": "normal",
           "work": false,
           "is_default": true,
           "calendar": true,
           "description": ""
         }
       ]
     }
     ```
   - 首次写入 `todos/personal.md` 或配置第一条数据源时按需惰性创建目录，用户只有主动创建第二个空间（隔离工作区）或自定义主池属性时才落盘 `config/domains.json`。
   - `demo::is_first_run(root)` 改为检测**是否尚未完成首次 AI 引擎初始化**（`!root.join("config/brain.json").is_file()` 且尚未在欢迎向导点过完成/跳过），彻底解除 `domains.json` 对整个系统的启动封锁。

2. **空间字段收敛（向后兼容读取，新建/UI 零噪音）**：
   - 用户与 AI 工具（`setup_tools`）创建隔离工作区时，仅需关心 3 个核心输入：**名称（`label`）**、**ID（可由名称自动 slug 推导）**、**是否严格隔离（`isolation`，新建工作区默认 `"strict"`，主池固定 `"normal"`）**，可选配颜色（`color`）。
   - `short_label`、`brief_tag`、`inbox_dir` 从新建表单与 `setup_tools` 参数文档中移除，全部由后端自动推导（`short_label = label`、`brief_tag = label`、`inbox_dir = format!("inbox/{id}")`）；老配置文件中的存量字段继续原样解析保留。

3. **待办轻量标签（`#tag`）替代非隔离生活域（`backend/src/data/todos.rs`）**：
   - 支持在待办文本中识别轻量标签 token（如 `#家庭`、`#阅读` 或反引号包裹的 `` `#family` ``），解析出 `Todo.tags: Vec<String>` 供前端筛选芯片使用（不参与 `todo_id` 哈希，增删改标签零迁移成本，不切分文件与记忆）。

---

### 2.2 数据源（Connections）扁平化与去 Bucket 化（`backend/src/base/sources.rs`）

将信源从“域的附属字典”升级为一级连接实例（v1 老格式启动时一次性迁移，不再读取），同时解开同平台多账号限制并隐藏微信分桶。

#### `config/sources.json` v2 结构
```json
{
  "version": 2,
  "connections": [
    {
      "id": "feishu-work",
      "kind": "feishu",
      "label": "Acme 飞书",
      "enabled": true,
      "workspace": "work",
      "config": {
        "profile": "work",
        "collect_recent_messages": true,
        "collect_tasks": true
      }
    },
    {
      "id": "github-personal",
      "kind": "github",
      "label": "GitHub",
      "enabled": true,
      "config": {
        "repos": ["owner/project"]
      }
    }
  ],
  "wechat": {
    "enabled": true
  }
}
```

微信分流规则不在 `sources.json` 里：磁盘上仍存于 `inbox/wechat/buckets.json`（微信采集进程按它分流）。`GET /api/config` 把它呈现为按匹配顺序排列的 `wechat_routing` 列表（`{workspace, chat_keywords, content_keywords, scoped_rules, is_default}`，桶名作为隐藏的稳定 `bucket` 字段保留），`POST /api/config` 只接受完整的 `wechat_routing` 列表并写回 `buckets.json`：
```json
"wechat_routing": [
  { "workspace": "work", "chat_keywords": ["Acme", "研发群", "re:^Acme.*(项目|测试)"], "content_keywords": [], "scoped_rules": [], "is_default": false },
  { "workspace": "side", "chat_keywords": ["Studio", "客户对接"], "content_keywords": [], "scoped_rules": [], "is_default": false }
]
```

#### 迁移与存储路径不变量
1. **`workspace` 缺省即默认主池**：单空间用户添加连接时无需填写 `workspace`，解析时自动落到 `reg.default_domain().id`。
2. **v1 一次性迁移（不再兼容读取）**：
   - 已定稿（2026-12-21）：读写只认 `connections`；旧的 `domains.<id>.<kind>` 文件对所有读取方都是硬错误。`zeno-server` 启动时由 `sources_migration` 自动转换（亦可 `zeno-runtime migrate-sources [--apply]`），每个分区变成主连接 `<域>-<类型>`，原文件备份到 `state/backups/sources-v2-<时间>/`。契约见 [phase3-config-api.md](phase3-config-api.md)。
   - 快照目录向后兼容：某 `(workspace, kind)` 下的首个主连接（或由 v1 升级而来的连接）保持原输出目录 `<inbox>/<kind>`（`mail` 保持 `<inbox>/mail/<account>`），**确保已有增量同步游标与历史快照 100% 不断裂**；同一工作区下添加第 2 个同类型连接（例如第二个 GitHub 账号）时输出到 `<inbox>/<kind>/<connection_id>`。
3. **消灭用户侧微信 `Bucket`**：
   - 在 UI 和 `setup_tools` 中不再出现“分桶名称”、“默认桶重排”概念：未命中任何隔离工作区规则的微信会话，天然归入默认主池。
   - 存储不变：`inbox/wechat/buckets.json` 仍是唯一的分流规则文件，控制台与 `zeno_configure_domains` 只通过 `wechat_routing` 视图读写它（保存时按工作区顺序排列，桶名与 `ignore_chats` 原样保留），微信采集进程的读取契约不变。

---

### 2.3 本地代码仓与 Obsidian 库的隔离弹性化

1. **本地代码仓（`backend/src/data/projects.rs`）**：
   - 支持扁平登记或默认归属主池；只有绑定到 `strict` 隔离工作区的仓库才纳入该工作区的排他围栏。
   - 在默认主池的待办或问 Zeno 中，可自由访问默认主池仓库及用户手选的任意非 `strict` 本地文件夹；一旦手选或命中了绑定在某个 `strict` 隔离工作区（如 `work`）下的仓库，会话自动升级为 `work` 隔离作用域（见 §3.1），防止把公司仓库代码带入非隔离上下文。

2. **Obsidian 笔记库（`backend/src/data/note_vaults.rs`）**：
   - 解除“所有空间的 `root_dir` 绝对禁止重叠”的一刀切限制，改为**按 `isolation` 级别校验**：
     - `isolation: normal` 的空间之间允许共用同一个 Obsidian Vault（通过 `inbox_subdir` 区分写入子目录）；
     - `isolation: strict` 的隔离工作区，其生效根目录（可以是独立 Vault，也可以是主 Vault 下的专属隔离目录，如 `~/Obsidian/MainVault/Work` vs `~/Obsidian/MainVault/Personal`）必须与其它任何空间的生效根目录互不相等且互不父子嵌套。这样单个 Obsidian 库的用户无需被迫新建多个 Vault 也能实现目录级物理隔离。

---

## 3. 「隐性防火墙」：按「事」自动定界与三个出口卡点

由于 Zeno 支持 `claude`、`agy`、`codex` 等具备本地文件与命令执行工具的 CLI Agent，如果读阶段把 `work` 与 `side` 的文件同时暴露给模型，仅靠输出侧的词法匹配（`domain_guard.rs`）无法防御不含品牌词的语义、价格或代码逻辑泄密。因此采用**「交互层隐性按事触发 + 执行层物理沙箱挂载 + 输出层出口校验」**三合一机制。

### 3.1 按「事」自动推导会话作用域（`TaskScopeResolver`）

用户无需在界面上手动切域，每次启动或恢复 `AgentSession` 时按以下优先级自动锁定本次会话的 `ExecutionScope`：

1. **待办工作台会话（`Scope::Todo`）**：
   - 若用户显式指定了关联代码仓且该仓库归属于某个 `strict` 隔离工作区 `W`：若待办本身属于另一 `strict` 工作区 `W2 (W2 != W)`，直接拒绝跨域挂载；若待办属于默认主池，提示并按 `W` 隔离边界运行（或一键将该待办归入 `W`）。
   - 否则直接采用该待办自身的归属空间（`W` 或默认主池 `default`）。
2. **问 Zeno 对话（`Scope::Topic`）**：
   - 单空间模式：固定为默认主池（无任何跨空间摩擦）。
   - 多工作区模式：默认处于**统筹视角（`Overview`）**；当用户在话题上选定某工作区标签，或调用 `zeno_prepare_worktree(repo)` 命中某 `strict` 隔离工作区 `W` 的仓库时，该话题自动绑定并收紧到工作区 `W`（防止在同一话题后续回合继续访问其他隔离工作区仓库）。
3. **后台分拣 / 巡检 / 自动任务卡**：严格绑定触发信源所属的工作区。

### 3.2 读写挂载矩阵（`backend/src/engines/brain/scope_paths.rs`）

| 当前会话作用域 | 可读范围（`allow_read`） | 硬性禁读（`deny_read`） | 可写范围（`allow_write`） |
| :--- | :--- | :--- | :--- |
| **隔离工作区 `W`（`strict`，如 `work`）** | `W` 的待办、收件箱、仓库、Obsidian 目录、`memory/domains/<W>.md` + **通用个人记忆（`SOUL.md` / `MEMORY.md` / `DECISIONS.md` 全局行，只读）** | **所有其他空间**的待办、收件箱、代码仓、Obsidian 目录、其他 `memory/domains/*.md`，以及原始 `inbox/wechat`、`state` | `W` 的待办/草稿、本会话预授权的 `<worktree_root>/<session_id>` 槽位（或 `W` 下标记 `edit_mode: direct` 的目录） |
| **默认主池（`normal`）** | 默认主池（及所有其他 `normal` 分组）的待办、收件箱、仓库、Obsidian 目录 + 通用个人记忆 | **所有 `strict` 隔离工作区**的私有代码仓、专属收件箱、专属 Obsidian 目录与 `memory/domains/<strict>.md`（防日常邮件/网页注入偷读商业代码） | 默认主池待办/草稿、本会话 Worktree 槽位及主池直改目录 |
| **问 Zeno 统筹视角（主人主动开启 `all`）** | 跨空间待办概览与只读协调（遵循 `full_access` 既有策略） | `chat_secret_paths` 密钥目录与系统核心控制文件 | 任何落盘产物（草稿、笔记、记忆提案、拉分支）必须落向单一目标空间并过 §3.3 出口护栏 |

> **关键改进**：在默认主池不再因为“生活分了好几个域”而自己人防自己人；而在 `work` 与 `side` 之间，以及外部日常渠道与 `work`/`side` 私有代码仓之间，依然保持进程级 `deny_read` 物理隔离。

### 3.3 三个出口护栏（`domain_guard.rs` & `memory/`）

1. **出口一：对外消息与交付草稿（`zeno_draft_reply` / `zeno_save_todo_draft` / `zeno_save_note`）**
   - `domain_guard.rs` **仅为 `isolation: strict` 的隔离工作区构建敏感身份词表**（工作区名称、别名、专属群关键词、专属仓库与组织名、`domain_guard.json` 补充词）；`normal` 空间不再产生任何词法拦截标记，彻底根除日常词汇误报。
   - 凡是发往空间 `T`（含默认主池）的对外回复草稿或笔记，一旦包含任一 `S != T` 的 `strict` 工作区敏感词，立即拦截并记入 `state/domain_guard.jsonl`。
2. **出口二：代码执行与 Worktree 创建（`zeno_prepare_worktree`）**
   - 绑定在隔离工作区 `W` 的会话只能为 `W` 名下的仓库创建 Worktree；
   - 未绑定工作区的话题首次对某个属于 `strict` 工作区 `W` 的仓库调用 `zeno_prepare_worktree` 时，自动将会话绑定收敛至 `W`（若本会话此前已挂载过另一 `strict` 工作区 `W2` 的仓库，则直接拒绝并提示另开话题）。
3. **出口三：记忆双层分流（「通用个人层」vs「工作区专属层」）**
   - **默认主池不建 `memory/domains/personal.md` 双轨文件**：默认主池的日常事实、人物、偏好、通用工程规范统一进入通用个人层（`memory/MEMORY.md`、`memory/DECISIONS.md` 及全局实体页 `memory/people/*.md`）。
   - **允许从工作区会话沉淀通用习惯**：在 `work` 或 `side` 的交互对话/待办工作台中，允许调用 `zeno_propose_memory(scope: "global")` 提议通用编码偏好或沟通规则——代码强制经过 `domain_guard::enforce(root, "memory", "global", ...)` 校验，确保**零 `strict` 专有标识**且经主人审批后才写入 `MEMORY.md`，次轮即可跨工作区共享。
   - **夜间整理（`memory-dream`）对齐双层**：默认主池的夜间整理面向通用个人层生成提案（自动过 `global` 出口护栏）；`strict` 隔离工作区的夜间整理仅写入各自的 `memory/domains/<W>.md`。

---

## 4. 前端与对话引导减重清单

### 4.1 首次启动引导（`web/src/components/Onboarding.tsx`）
- 保留现有的极简一步选 AI 引擎（本地 CLI 或 Fast Brain API / Ollama）。
- 点击保存后**直接进入主界面可用态**（不再把用户塞进“请先告诉我有哪几个工作域”的建域流程）。
- 今日工作台空状态提供 3 个零概念快捷入口：`+ 记一条待办`、`连接飞书 / GitHub / 邮箱 / 微信`、`在问 Zeno 直接开聊`。

### 4.2 单空间模式下的全局“去域化”（`domains.list.length === 1`）

| 界面位置 | 现有表现 | 单空间模式（默认）表现 | 多工作区模式（`N >= 1` 个隔离区）表现 |
| :--- | :--- | :--- | :--- |
| **左侧导航栏**（`Sidebar.tsx`） | 常驻显示域列表与各域计数 | **完全隐藏空间列表区**，仅展示待办队列 / 已延后 / 已完成 / 问 Zeno | 展示精简的「工作区」过滤项（默认停留在“全部”统一队列） |
| **快速新建待办**（`QuickAddDialog.tsx`） | 必填「域」下拉选择行 | **隐藏「域」这一行**，输入标题回车即入默认主池（支持写 `#标签`） | 默认选中当前过滤空间或主池，可切换工作区 |
| **今日待办队列**（`TodayCockpit.tsx`） | 每张卡片带域徽章，支持按域分组 | **隐藏域徽章与“按域分组”选项**，支持按 `#标签` 筛选 | 仅对属于隔离工作区（如 `Work` / `Side`）的待办显示醒目身份徽章，默认主池待办保持干净无冗余徽章 |
| **问 Zeno 顶栏**（`AskZenoWorkspace.tsx`） | 显示全局 / 聚焦域切换器 | **隐藏域切换器** | 保留可选的「限定工作区」胶囊（不选即默认统筹） |
| **MCP 工具参数**（`mcp/schema.rs`） | `zeno_list_todos` / `zeno_add_todo` 等常需传 `domain` | **`domain` 参数全部改为可选**，省略时自动取当前绑定工作区或默认主池 | 同左 |

### 4.3 设置页结构重组（原 `DomainsConfigPanel.tsx` 已拆分到 `web/src/components/settings/`）

将原本耦合在一起的「域与数据源」拆成符合直觉的一主一辅两块：

1. **一级导航：`数据源`（Connections）—— 面向 100% 用户**
   - 顶部直接展示已启用连接与 `+ 添加数据源`（飞书、企业微信、GitHub、CNB、GitLab、钉钉、邮箱、微信、Obsidian 笔记库）。
   - 单空间下表单只问账号/仓库/授权，**绝不出现“域”或“分桶”字眼**。
   - 当用户创建了隔离工作区后，每张连接卡片右上角才出现 `工作区：[默认个人 ▾]` 选择器；微信卡片中才出现简洁的「隔离工作区分流规则（群名/关键词 → 工作区）」。
2. **进阶导航（或底部入口）：`隔离工作区`（Workspaces）—— 仅面向多身份防串域用户**
   - 单空间时展示一句话说明：*“当前所有待办与记忆默认互通。若你同时兼顾主业与副业，可创建隔离工作区开启防串域防火墙。”* + `[+ 新建隔离工作区]`。
   - 对已有多个历史域的老用户，非默认域卡片提供一键 **「合并回默认空间…」** 操作（见 §5.2）。

### 4.4 对话式配置工具瘦身（`backend/src/setup/setup_tools.rs`）
- `zeno_configure_source`：移除 `if demo::is_first_run(root) { return err("尚未创建任何域...") }` 限制；`domain` / `workspace` 改为可选参数，不传直接绑入默认主池。用户对 Zeno 说*“帮我连一下 GitHub 和邮箱”*，一步直出授权卡片，无需先建域。
- `zeno_configure_domains`：定位收敛为“当用户明确表示需要把主业/副业隔离时，创建或管理隔离工作区及微信分流词”。

---

## 5. 存量数据（`~/ZenoData`）无损迁移与合并方案

### 5.1 启动时自动迁移（升级零感知，不丢任何状态）
1. **已有 `config/domains.json` 的老用户**：已有域、`todos/<id>.md`、`inbox/<id>/` 与 `inbox/wechat/buckets.json` 原样读取；v1 `sources.json`（`domains.<域>.<类型>`）在 `zeno-server` 启动时自动一次性迁移为 `connections`（备份原文件，source key、快照目录、同步游标与凭据名不变；手动预演 / 执行：`zeno-runtime migrate-sources [--apply]`），之后不再读取 v1 格式。
2. **无 `config/domains.json` 的全新目录**：自动走内置 `personal` 单空间，零阻塞启动。

### 5.2 老用户一键减负：空间合并工具（Collapse Non-Sensitive Domains）

针对老用户此前被迫创建的非敏感生活域（例如 `family`、`life` 等），提供 CLI 命令 `zeno-domains merge --from <id> [--into <default_id>] [--tag <label>]` 与控制台设置页的「合并回默认空间」按钮，单事务原子完成（写前全量备份至 `state/backups/`）：

1. **待办合并**：将 `todos/<from>.md` 的四个分区任务追加合并至 `todos/<into>.md` 对应分区（可选为未完成项自动补上 `#<from_label>` 标签），历史归档 `todos/archive/<from>-YYYY-MM.md` 保留可读；
2. **记忆回归通用层**：将 `memory/domains/<from>.md` 及其 `people/`、`projects/` 实体页无损迁入通用个人记忆层（`memory/MEMORY.md` 与全局实体页），原文件移入备份；
3. **连接、仓库与路由自动改绑**：将 `sources.json`、`inbox/wechat/buckets.json`、`projects.yaml`、`events.json` 中指向 `<from>` 的条目自动改指 `<into>`；
4. **保留别名不断链**：将 `<from>` 的 `id`、`label` 与原 `aliases` 自动并入 `<into>.aliases`，移除 `domains.json` 中的 `<from>` 项——所有外部脚本、历史消息的 `domain` 标记继续自动解析到默认主池，不会触发任何 `unknown domain` 报错。

---

## 6. 分阶段实施路线（Phased Rollout）

每个阶段均可独立编译、通过全量测试并可单独发布，风险逐层收敛：

### Phase 1：零配置默认主池 + 单空间全局 UI 隐身 + MCP `domain` 参数可选化
- **后端**：
  - `config.rs` / `demo.rs`：`Domains::load` 支持缺失 `domains.json` 时回退内置默认主池（`personal`, `isolation: normal`）；更新 `first_run` 判定逻辑为 AI 引擎初始化状态；
  - `mcp/schema.rs` & `mcp/tools.rs` & `setup_tools.rs`：核心待办/检索/信源配置工具的 `domain` 参数改为可选（缺省取绑定域或 `default_domain`），解除 `configure_source` 对 `domains.json` 必须落盘的前置拦截；
  - `domain_guard.rs`：确认仅 `isolation: strict` 空间参与词表提取，将 `setup_tools` 中默认主池的默认 `isolation` 修正为 `normal`（仅新建的额外隔离工作区默认 `strict`）。
- **前端**：
  - `Onboarding.tsx`：选完引擎直接进入可用态；
  - `Sidebar.tsx`、`QuickAddDialog.tsx`、`TodayCockpit.tsx`、`AskZenoWorkspace.tsx`：在 `domains.list.length === 1` 时隐藏所有域切换栏、域下拉框、域徽章与按域分组项。

### Phase 2：按「事」自动定界、记忆双层打通与 Obsidian 同库子目录支持
- **后端**：
  - `scope_paths.rs`：收紧默认主池对 `strict` 隔离工作区私有目录的 `deny_read`，同时确保 `strict` 工作区会话始终只读挂载通用个人记忆层；
  - `sessions/` & `mcp/tools.rs`（`zeno_prepare_worktree`）：支持从待办关联仓库或话题首个 `strict` 仓库自动收敛绑定会话工作区，拒绝同一会话跨两个 `strict` 工作区混挂仓库；
  - `memory/` & `events/dream.rs`：默认主池统一读写通用个人记忆层（不再新建重复的 `memory/domains/<default>.md`），允许 `strict` 工作区交互会话在通过 `domain_guard` 全局校验后提议通用个人偏好；（**记忆部分已实现**，2026-12-20：见 [memory-system.md](memory-system.md) §0.1 拍板 #23；存量 `memory/domains/<default>.md` 在 `zeno-server` 启动时自动合并并删除（手动：`zeno-runtime memory-merge-pool [--apply]`；2026-12-21 起读取路径不再兼容旧文件）；待办工作台 `todo_ade` 会话可提议全局）
  - `note_vaults.rs`：放宽 `normal` 空间共享 Obsidian Vault，支持 `strict` 工作区使用同一大库下的不重叠独立子目录。

### Phase 3：数据源连接一级化（`sources.json` v2）与去微信 Bucket 化
- **后端**：
  - `sources.rs` / `sources_api.rs` / `config_api.rs`：`sources.json` 只认 `connections` 扁平实例结构（v1 由 `sources_migration.rs` 在启动时一次性迁移），微信分流以 `wechat_routing` 视图读写 `buckets.json`，解锁同工作区多同类型信源实例。
- **前端**：
  - 原 `DomainsConfigPanel.tsx` 拆分为 `web/src/components/settings/` 下一级直觉化的 `SourcesConfigPanel.tsx`（「数据源」）与轻量的 `WorkspacesConfigPanel.tsx`（「隔离工作区」），两者共用 `ConfigDraftProvider.tsx` 的草稿；单空间下彻底隐藏工作区归属与微信路由卡片。
- **状态**：**已实现**（2026-12-21，随 `feat/lightweight-workspaces` 合并入 main，9d1990b）：读写两侧、两个设置分区共用一份草稿、微信分流规则始终按工作区顺序保存、移动连接时固定旧凭据名、额外连接不借用本机 gh / Git 身份；契约见 [phase3-config-api.md](phase3-config-api.md)。范围：第二个飞书 / 企业微信连接不支持，多邮箱用 `accounts[]`；`buckets.json` 仍是磁盘上的分流规则文件（API 视图为 `wechat_routing`）。

### Phase 4：待办 `#tag` 轻标签与老用户「一键合并回默认空间」工具
- **后端**：
  - `todos.rs`：解析任务行 `#tag` 标签并在 `/api/overview` 返回；
  - `config_api.rs` & `bin/zeno-domains.rs`：实现 `merge` 原子合并事务（待办 + 记忆 + 信源 + 路由 + 别名继承 + 自动备份）。（**后端 + CLI + HTTP 已实现**，2026-12-21：`backend/src/setup/domain_merge.rs`，契约见 [phase4-merge-api.md](phase4-merge-api.md)；控制台向导：`web/src/components/settings/WorkspaceMergeDialog.tsx`）
- **前端**：
  - 今日列表支持轻量 `#tag` 过滤胶囊；「隔离工作区」设置页上线非敏感历史域一键「合并回默认空间」向导。
