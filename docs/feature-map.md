# Zeno Console Feature Map

> 从真实用户视角梳理 Zeno 控制台的核心用户路径，为日常改动自检、运行时巡检（`scripts/verify-runtime.mjs`）和回归验收提供统一地图。
> 维护原则：只记录真实存在的入口、行为与验证锚点；每当控制台新增核心路径、重命名设置分区或调整关键接口时，同步更新本文。

## 使用方式

1. **改代码前**：按改动范围定位受影响的路径与不变量（尤其是单空间/多工作区隔离、人机审批门禁、只读接口语义）。
2. **改代码后**：先运行 `node scripts/verify-runtime.mjs` 对隔离 `--demo` 实例做首页与核心只读 API 巡检；涉及前端 UI 或交互变更时，追加 `--browser` 执行无头浏览器零报错巡检并查看临时截图，再对照下文锚点核对改动路径。

---

## 1. 首次引导（Onboarding 与 Demo 横幅）

### 入口
- **自动触发**：首次访问控制台首页 `/` 时，若 `GET /api/config` 返回 `first_run: true` 且 `demo: false`，同时浏览器 `localStorage["zeno.welcome.dismissed"] !== "1"`，自动弹出 `WelcomePanel`（`web/src/components/Onboarding.tsx`）。
- **手动重开**：在「设置 → 常规（General）」中触发重新打开欢迎向导（`onReopenWelcome`）。
- **演示模式横幅**：以 `zeno-server --demo` 启动时，`GET /api/config` 返回 `demo: true`（`GET /api/overview` 亦返回 `demo: true`），控制台主区域顶部展示 `DemoBanner`，且不自动弹出 `WelcomePanel`。

### 预期行为
- 用户可在 `WelcomePanel` 顶部切换界面语言（`zh-CN` / `en`），在「本地 CLI（`claude` / `agy`）」与「Fast Brain（API / Ollama）」两种引擎模式之间切换，支持探测可用性与保存 API Key（Keychain / 环境变量名）。
- 保存引擎配置后立即关闭引导并落到可用的 Today 视图——默认内置 `personal` 池无需预先建域即可使用。
- 已完成初始化（存在 `config/domains.json` 或 `config/brain.json`）后，`first_run` 变为 `false`，并自动清理本地 `zeno.welcome.dismissed` 标记。
- Demo 模式下所有外部采集器默认关闭、AI 自动分拣暂停，不触碰真实用户数据目录（数据位于隔离临时目录 `$TMPDIR/zeno-demo`）。

### 验证锚点
- **源码锚点**：`web/src/App.tsx`（`setupFlags` / `welcomeOpen` / `isDemo`）、`web/src/components/Onboarding.tsx`（`WelcomePanel`、`DemoBanner`）、`backend/src/demo.rs`（`is_demo`、`is_first_run`）。
- **API 锚点**：
  - `GET /api/config`：返回 `200`，包含布尔字段 `demo`、`first_run` 与字符串 `locale`。
  - `GET /api/brain`：返回 `200`，包含 `config` 与 `providers` 列表。
- **DOM / 行为锚点**：
  - `--demo` 实例打开 `/` 后，页面完成挂载（退出 `.zeno-splash` 启动占位），主内容区可见 Demo 横幅与三个演示域（`work`、`side`、`personal`）。
  - 首屏加载过程无未捕获 `console.error` 与 `pageerror`。

---

## 2. Today 队列与行内 Todo 工作台

### 入口
- **默认主视图**：访问 `/` 默认进入 Today 视图（`view === "today"`，可在「设置 → 常规」将默认视图切换为 `today` 或 `ask`）。
- **左侧导航栏（`Sidebar`）**：切换「待处理队列（`queue`）」、「已延后（`snoozed`）」、「已完成（`done`）」及多空间模式下的工作区范围（`all` 或具体域 ID）。
- **快捷入口**：
  - 新建待办：`Alt+N`（或单键快捷键模式下的 `N`）打开 `QuickAddDialog`。
  - 全局搜索：`Cmd/Ctrl+K`（或单键 `/`）打开 `GlobalSearchDialog`，可直接跳转到对应 Todo、工作区或对话会话。
  - 提醒铃铛：侧栏/顶栏 `ReminderBell` 查看临期或逾期提醒。

### 预期行为
- **队列分层与筛选**：按待你接手（全自动待确认交付 + Zeno 处理完/失败的待办；看过也保留，直到完成、延后、继续追问或通过右侧详情顶栏「移回待办」放回常规列表）、Zeno 处理中（running）、待办（合并原进行中与普通待办）三层组织列表；支持按紧急度（`urgency`）、优先级（`priority`）和工作区（`domain`，单空间模式及单个工作区视图下自动隐藏，按工作区/优先级时直接平铺组头不嵌套）分组；支持关注过滤（逾期/今日）与 `#tag` 标签过滤。
- **行内 Todo 工作台（`TodoWorkbenchPane`）**：宽屏右侧分栏、窄屏抽屉展示选中 Todo 的完整上下文，包含：
  - 来源证据（`SourceEvidence`），点击可拉起 `MessageContextDrawer` 查看同域原消息上下文（`GET /api/message/context`）。
  - 合并提示卡（`MergeHintCard`），仅提示关联提交已合入，不自动关闭待办或外发消息。
  - 附件条（`TodoAttachmentStrip`）与预览弹窗（`FilePreviewDialog`，`GET /api/todos/attachments`、`GET /api/files/preview`）。
  - 交付物与草稿面板（`TodoResultsPanel`）：顶栏右上角按钮展开 / 收起，展开后不挡输入、点别处不会自动关闭；有新文件或草稿更新时按钮亮点；没有交付物和草稿时不显示。
  - 行内外发草稿区（`TodoDraftSection`），遵循「所有外发先拟稿、人工确认后再发」红线。草稿按主人平时的语气改写，下方一行小字（`DraftVoiceNote`）说明参考了哪些消息，或标明这是未改写的 AI 原稿（`docs/design/reply-voice.md`）。
  - 行内 Agent 会话线程（`ZenoSessionThread` + `SessionComposer`），按当前 Todo 所属域自动绑定隔离边界。
  - 下一句建议（`SessionNextInput`）：agent 停下后显示预测的下一句，点击即发送，也可先改再发；需要主人决定时改为列出事项。合并、推送、发布只有主人点名才放行，否则会话内 `git push` 被锁住（`docs/design/owner-habits.md`）。
  - 记忆列表（`MemoryPanel`，设置 → 记忆与技能 → 记忆）：按含义分组（待你裁决、约定与偏好、承诺、Zeno 知道的事），可按组筛选；点一行展开来源、日期与编辑 / 归档；全库历史、显示已归档、批量拆分到实体页在「⋯」菜单。
  - 学到的习惯（同一列表「约定与偏好」里标「自动学到」的行）：每晚从主人在待办会话里打的字学习，直接在该工作区的新会话生效；展开可看依据的原话，可一键撤销或恢复；默认工作区的习惯列在「全局」下，停用的习惯在「已归档」组。`GET /api/memory/habits`、`POST /api/memory/habits`（`{domain, id, action: undo|restore}`）。
- **空态与完成反馈**：勾选完成、延后、改截止时间时通过 `todo_versions` 乐观锁防止并发覆盖，冲突时返回 `409` 并带最新列表回刷。

### 验证锚点
- **源码锚点**：`web/src/components/TodayCockpit.tsx`、`web/src/components/TodayQueueParts.tsx`、`web/src/components/todo-workbench/TodoWorkbenchPane.tsx`、`web/src/components/QuickAddDialog.tsx`、`web/src/components/GlobalSearchDialog.tsx`、`web/src/components/MessageContextDrawer.tsx`。
- **API 锚点**：
  - `GET /api/overview`：返回 `200`，包含 `todos`（按域聚合的数组）、`todo_versions`、`todo_workbenches`、`merge_hints`、`demo`。
  - `GET /api/sessions/next_stats`：返回 `200`，按域返回预测下一句的回应数与命中数（`domains.<id>.answered` / `hits`）。
  - `GET /api/domains`：返回 `200`，包含当前生效的工作区清单（`--demo` 下为 `work` / `side` / `personal`）。
  - `GET /api/outbox`、`GET /api/todos/attachments`、`GET /api/message/context`：均严格按单域隔离返回，跨域查询不泄漏数据。
- **DOM / 行为锚点**：
  - Demo 模式下 Today 队列非空，切换 `queue` / `snoozed` / `done` 与点击任意待办行可正常展开右侧工作台，无运行时报错或白屏。

---

## 3. Ask Zeno 对话与卡片

### 入口
- **全页模式**：点击左侧导航「Ask Zeno」切换 `view === "ask"`（`AskZenoWorkspace mode="page"`）。
- **全局抽屉模式**：任意页面按 `Cmd/Ctrl+J`（或移动端顶栏入口）唤起 `AskZenoDrawer`（`AskZenoWorkspace mode="drawer"`），支持一键展开到全页。
- **上下文带入**：从 Todo 工作台、全局搜索快捷提问或设置引导（`conversationalSetupRequest`）带预设提示词进入对话。

### 预期行为
- **多会话与流式运行**：左侧 `SessionRail` 管理主会话与历史会话（支持未读角标、运行中状态、待审批提示）；发送消息走 `POST /api/chat/ask` SSE 流，页面刷新或重连后通过 `POST /api/chat/attach` 从 `after_seq` 续播同一运行日志；运行中支持排队（`/api/chat/queue`）与支持引擎的实时引导（`/api/chat/steer`）。
- **引擎与权限控制**：顶部 `EnginePicker` 切换聊天引擎、模型与推理强度（`EffortSlider`），并可配置对话权限模式。
- **富交互卡片（`AskMessageRow`）**：
  - `ChoiceCard`：结构化选项快速回复。
  - `HtmlViews`（`web/src/components/html-view/`）：agent 用 `zeno_show_html` 展示的 HTML 页面，直接显示在回复里，自动适应高度，可放大、看源码；点带 `data-reply` 的选项只填入输入框，不发送。页面在沙箱 iframe 中运行，不能联网，也读不到控制台。待办会话共用。
  - `DraftCard`：受控外发草稿审阅卡（批准/编辑/丢弃），同样显示语气来源。
  - `PermissionCard`：工具调用权限审批卡。
  - `SourceSetupCard`：对话式信源配置引导卡。
  - `SessionApprovalCard` & `TaskGroupCard`：单任务或任务组的会话提案审批卡。
  - `SubagentGroup` + `SpawnCardDrawer`：子 Agent 并行执行进度与回报抽屉。
- **附件与分享**：支持拖拽/选择图片与文档上传（`POST /api/chat/attachments/<session_id>`，文档以 `sandbox` 下载提供、不内联执行脚本）及多选消息生成分享图。

### 验证锚点
- **源码锚点**：`web/src/components/ask/AskZenoWorkspace.tsx`、`web/src/components/AskZenoDrawer.tsx`、`web/src/components/ask/useAskZeno.ts`、`web/src/components/ask/AskMessageRow.tsx`。
- **API 锚点**：
  - `GET /api/chat/sessions`：返回 `200`，列出当前会话摘要。
  - `GET /api/chat/engines`：返回 `200`，返回可用聊天引擎与模型目录。
  - `GET /api/chat/main`：返回 `200`，返回主会话信息。
  - `GET /api/html_view?session=<id>&title=<标题>&at=<时间>`：返回 `200` 与 `page`；没有对应页面时 `page` 为 `null`。
  - `GET /api/chat/main/history?before=<YYYY-MM:行号>&limit=<n>`：返回 `200`，只读返回主会话窗口之前的归档消息（默认 30、最多 100 条，旧的在前）与 `next_before`（没有更早消息时为 `null`）；游标格式错误返回 `400`。
  - `POST /api/chat/session/rename`：`{id, title}` 重命名话题（1–60 字，不改变更新时间）；主会话或空标题返回 `400`，回复进行中返回 `409`（`code: busy`）。
- **DOM / 行为锚点**：
  - 切换到 Ask Zeno 视图或按下 `Cmd/Ctrl+J` 打开抽屉时，建议提示词、会话侧栏与输入框正常渲染；无引擎配置时明确提示而不崩溃。

---

## 4. 数据源与工作区设置

### 入口
- **快捷键与侧栏**：按 `Cmd/Ctrl+,` 或点击左侧栏底部「设置」打开 `SettingsModal`（`web/src/components/SettingsModal.tsx`）。每个设置页的子 Tab 栏（`SettingsTabBar`，`[data-settings-tabs]`）固定在滚动区顶部，切换子 Tab 后内容回到顶部。
- **分区导航**：
  - **数据源（`sources`）**：数据源连接、微信隐私/分流规则、Obsidian 笔记库与隔离工作区都在这一页；存在多个工作区时，分区名显示为「数据源与工作区」。

### 预期行为
- **单空间零配置隐身**：当仅存在 1 个工作区时，控制台全局隐藏域筛选器、域徽标与按域分组；「数据源」页不显示工作区标签栏、归属工作区选择器与微信路由编辑，仅在页面最底部展示引导说明、「新建隔离工作区」与「回复要求」按钮（后者打开该空间的设置弹窗）。
- **工作区标签栏（多工作区）**：`全部 | 各工作区 | +`，标签是同一份草稿上的范围筛选（`scope`），有未保存改动的标签显示琥珀色圆点。
  - **全部**：连接卡片按工作区分组（点组标题跳到该工作区标签），随后是完整的微信卡片（跨工作区匹配顺序与测试工具只在这里）与所有工作区的 Obsidian 配置。
  - **工作区标签（`WorkspaceTab.tsx`）**：依次为工作区卡片（编辑弹窗里可填「回复要求」，对该工作区的回复草稿生效）、该工作区的数据源、微信分流规则、Obsidian 与本地仓库；尚未保存的工作区不显示 Obsidian。
  - **本地仓库（`RepoParts.tsx`）**：已登记仓库（`config/repos.json`）随整页草稿增删改，可设置文件夹、名称、关键词、远程仓库、修改方式与归属工作区；移入或移出严格隔离工作区需二次确认，验证设置原样保留。只在数据源目录里扫描到的仓库（`GET /api/domains/repos`）只读列出，可一键登记。单空间时直接显示在页面上。
- **数据源一级化（`SourcesConfigPanel`）**：
  - 支持新增 `feishu`、`wecom`、`github`、`cnb`、`gitlab`、`dingtalk`、`mail` 等连接器，自动探测本机 CLI 与 Keychain 凭据状态（`GET /api/sources/discover`）。
  - 多工作区模式下支持将连接器分配或迁移至指定工作区（在连接的配置弹窗中操作，已保存连接迁移需二次确认），并管理微信路由规则与敏感会话黑名单（`deny_chats` / `mention_only_chats`）。
  - **微信 AI 智能分类（`WechatAutoClassifyDialog`，纯逻辑在 `autoClassify.ts`）**：微信卡片「隔离工作区分流规则」顶部的「AI 智能分类」按钮（`[data-wechat-auto-classify]`）打开二级弹窗，先说明会发送什么，点「开始分析」才发请求；「参考最近消息」默认关闭。结果分批返回，可「分析下一批」；只默认勾选把握较大的归类和已拉黑规则的清理，拉黑、仅 @我、通用规则和「没有匹配」的清理都要手动勾选。实际去向与所选不同时在该行提示（`[data-auto-classify-conflict]`），连带影响到没选的会话时在底部提示（`[data-auto-classify-collateral]`）。「停止」、关闭弹窗或离开页面会同时停掉后端的 AI 引擎；没应用就关闭，建议过的会话下次会再出现。点「应用到草稿」写入统一草稿，由主人点「保存」落盘。
  - **微信采集插件（`wechat.plugin`）**：微信卡片的「采集插件」标签中拖入插件包（zip）安装：先校验（系统与架构、文件清单与 SHA-256），弹窗显示名称、版本与校验值，点「安装」后才解包并运行 `manifest` + `check`，再显示状态、提示、可复制的命令与插件选项；拖入新包即升级，新版本不可用时保留旧版本；可「重新检测」「卸载」。未安装时不能开启，与本地微信快照互斥，对话工具不能安装或设置它。插件消息经过同一套黑名单、脱敏与分流后写入，ID 为 `wx4:<数字>`；启用后最近会话列表来自插件（`recent_chats_source: "plugin"`），只随同步更新：保存插件设置或点列表的「刷新」会先同步一次微信，列表上会显示上次同步的失败原因。
- **工作区管理与合并（工作区标签顶部的卡片）**：
  - 新增/编辑工作区时校验 ID 规则与保留字，支持切换 `strict` / `normal` 隔离级别；修改默认工作区或删除工作区均通过 `ConfirmDialog` 二次确认，删除支持 Toast 撤销。
  - 非默认且已保存的工作区支持通过 `WorkspaceMergeDialog` 合并到其他工作区。
- **统一草稿与保存栏（`ConfigDraftProvider`）**：整页（所有标签）共用一份草稿与一个保存栏，Obsidian 卡片单独保存；仅在存在未保存修改或保存报错时显示底部 `ConfigSaveBar`（无脏改时隐藏）；侧栏与设置分区显示未保存圆点提示。

### 验证锚点
- **源码锚点**：`web/src/components/SettingsModal.tsx`、`web/src/components/settings/SettingsTabBar.tsx`、`web/src/components/settings/ConfigDraftProvider.tsx`、`web/src/components/settings/SourcesConfigPanel.tsx`、`web/src/components/settings/WorkspaceTab.tsx`。
- **API 锚点**：
  - `GET /api/config`：返回 `200`，包含 `domains`、`connections`、`collector_schema`、`reserved_ids`、`usage`。
  - `GET /api/rules`：返回 `200`，返回微信路由与隐私规则。
  - `GET /api/wechat/chats`：返回 `200` 与 `{ok, chats: [{chat_name, chat_type, last_at}], source, plugin}`，供设置页搜索选择会话；不限于最近 14 天，从新到旧，同名只留最新一条，不含没有名称的会话；包含已屏蔽的会话，只给控制台使用。`source` 为 `plugin`、`wxvault3` 或 `null`（没有可用来源，列表为空）。
  - `POST /api/wechat/routing/suggest`：接收 `{run_id, include_messages, scope, exclude_chats, draft_domains, draft_routing, draft_policy}`，按草稿（工作区、规则、隐私策略）给未归类会话出建议，不写配置，记录用量（`kind: "wechat_route"`）。已保存策略或草稿策略屏蔽的会话都不发送（本地快照会同时比对备注、昵称和微信号；同名会话有一个被屏蔽就都不发送）。返回 `suggestions`、`pattern_suggestions`（`matched_chats` 为会命中的全部未归类会话）、`cleanup`（只在会话列表完整时给出）、`reviewed_chats`、`remaining`、`unanswered` 等；`analyzed_chats` = 建议数 + `kept_default` + `unanswered`。同一数据目录同时只跑一个，新的会取消旧的。错误：`400`（`single_workspace` / `ai_unavailable` / `invalid_draft`，后者写明哪一项无效）、`409`（`cancelled`）、`502`（模型出错或返回无法解析）。
  - `POST /api/wechat/routing/suggest/cancel`（`{run_id}`）：停止对应的分析并结束 CLI 子进程，返回 `200` 与 `{ok, cancelled}`；先于分析请求到达也有效。
  - `GET /api/wechat/plugin`：返回 `200` 与 `{ok, installed}`（未安装时为 `null`）。
  - `POST /api/wechat/plugin/inspect`（插件包原始字节，`application/octet-stream`）：只校验，不写入、不运行；`POST /api/wechat/plugin/install?sha256=` 安装主人确认过的同一个包；不合格的包返回 `400` 与原因。
  - `POST /api/wechat/plugin/test`（`{options}`）：返回 `200` 与 `{ok, check, error}`，不改变同步状态与断点；`POST /api/wechat/plugin/uninstall`：插件开启时拒绝。
  - `GET /api/sources/discover`：返回 `200`，返回本机 CLI/环境探测结果。
- **DOM / 行为锚点**：
  - 打开设置弹窗切换到「数据源（`sources`）」后，「全部」标签（`[data-workspace-tab="all"]`）可见连接器卡片（`[data-connection-card]`）与微信源区块（`[data-wechat-source]`），切到某个工作区标签（`[data-workspace-tab="<id>"]`）可见工作区卡片（`[data-domain-card]`），且 `Esc` 关闭弹窗正常、无控制台报错。

---

## 5. 任务会话审批与详情

### 入口
- **审批卡片入口**：在 Ask Zeno 对话流、Today 工作台或任务组卡片中渲染的 `SessionApprovalCard`（`web/src/components/SessionApprovalCard.tsx`）。
- **详情抽屉入口**：点击审批卡片上的详情/进度入口，打开 `SessionDetailDrawer`（`web/src/components/SessionDetailDrawer.tsx`），支持抽屉与宽屏弹窗形态切换。
- **相关设置入口**：「设置 → 编程闭环（`coding`）」中的工作树清单（`WorktreeInventory`）与运行器配置（`CodingLoopPanel`）。

### 预期行为
- **人机审批门禁（`SessionApprovalCard`）**：
  - 展示提案状态（`pending`、`auto_waiting`、`auto_queued`、`spawn_queued`、`executing`、`live_running`、`executed`、`failed`、`rejected`、`expired`）。
  - 批准前允许审阅并修改标题、提示词、目标工作区（已登记仓库 + 可选 Git worktree 分支 / 自定义目录 / 卡片专属 `session_dir`）、执行器与模型（`RunnerModelPicker`）、验收标准（`AcceptanceEditor`）、输入附件（`InputsEditor`）以及是否开启设计先行门禁（`designFirst`）。
  - 属于任务组且被挂起（`groupMember.held`）的卡片不单独展示批准按钮，由父级 `TaskGroupCard` 统一触发。
  - 仅在用户显式点击批准后才会实际启动后台执行器或变更工作树；运行中支持取消/停止与外部打开。
- **实时详情与交付物（`SessionDetailDrawer` + `TaskDeliveryPanel`）**：
  - 通过 `GET /api/proposals/session/stream`（SSE）持续订阅运行快照与结构化工具步事件（`read` / `write` / `think` / 命令执行及实时计时器），降级支持轮询 `/api/proposals/session/status` 与 `/api/proposals/session/events`。
  - 会话终态后展示总结与产物清单，附件下载走 `/api/deliverables/<domain>/<proposal_id>/<index>`（按域与索引强校验并强制 `Content-Security-Policy: sandbox`）。

### 验证锚点
- **源码锚点**：`web/src/components/SessionApprovalCard.tsx`、`web/src/components/SessionDetailDrawer.tsx`、`web/src/components/TaskSessionSections.tsx`、`web/src/components/CodingLoopPanel.tsx`、`web/src/components/CodingLoopRunnerSection.tsx`、`web/src/components/plugins/`（插件包拖放、确认与安装）、`web/src/components/WorktreeInventory.tsx`。
- **API 锚点**：
  - `GET /api/proposals`：返回 `200`，返回提案列表对象。
  - `GET /api/runners` & `GET /api/runners/models`：返回 `200`，返回已注册执行器与模型列表；通过插件包安装的执行器带 `package`。
  - `POST /api/runners/plugin/inspect`（插件包原始字节，`application/octet-stream`）：只校验，不写入、不运行；`POST /api/runners/plugin/install?sha256=` 安装主人确认过的同一个包，返回执行器列表与 `installed_id`；不合格的包返回 `400` 与原因。
  - `POST /api/runners/plugin/uninstall`（`{id}`）：返回执行器列表；当前默认执行器与手写命令返回 `400`。
  - `GET /api/worktrees`：返回 `200`，返回托管 Git worktree 清单。
- **DOM / 行为锚点**：
  - 打开「设置 → 编程闭环」无报错；有提案数据时审批卡状态徽标、工作区选择与详情抽屉可正常打开关闭，SSE 断连或无活动会话时优雅降级不抛未捕获异常。

---

## 6. 运行状态、健康横幅与日志排障

### 入口
- **顶栏告警角标（`DomainScopeBar`）**：当 `data.health.alerts` 非空时，桌面与移动端顶栏自动显示告警计数按钮（错误为红色、警告为琥珀色），点击弹出告警摘要并支持一键跳入状态面板。
- **设置 → 运行状态（`status`）**：点击侧栏同步/状态区域或「设置 → 运行状态」进入 `StatusPanel`（`web/src/components/StatusPanel.tsx`），包含三个子 Tab：`overview`（运行概览）、`schedules`（定时节奏）、`system`（日志排障）。

### 预期行为
- **健康横幅（`HealthBanner`）**：无告警时返回 `null` 不占位；存在告警时按严重级别排序（`error` 优先于 `warn`），每条告警一张卡片，展示开始时间与前往对应设置页的按钮；仅 AI 引擎告警展示最近一次成功运行时间（`brain.last_ok_at`）。
- **状态总览与手动操作（`StatusOverviewTab` / `StatusSchedulesTab`）**：
  - `overview`：顶部摘要条展示健康状态、后台服务数、AI 引擎快捷入口与最近同步时间；按「实时连接服务」与「后台任务与触发器」分组列出守护进程（支持一键跳转对应日志、重启已启用的飞书/企微流服务；未启用的实时服务显示「未启用」），并展示邮箱采集、飞书实时订阅与手动触发同步/新消息分拣试跑/兜底补抓的命令输出预览。
  - `schedules`：配置提醒轮询开关、间隔分钟数、最低提醒级别与免打扰静音时段；存在未保存改动时通过 `statusDirty` 在侧栏和设置导航标红点。
  - `system`（`StatusLogsTab`）：白名单多日志源排障面板，支持「近 7 天错误与警告」跨文件聚合视图、按日志源/级别/关键词（服务端搜索）/行数筛选，加载后停在最新一行。级别由写日志的一方标注；无级别的行不计数，含失败字样时仅弱高亮。Tab 角标为近 7 天错误数。日志中的密钥会掩码；诊断包（`.md`，可复制或导出）另隐藏邮箱与本地路径，且不含聊天内容、待办标题与任务输出。

### 验证锚点
- **源码锚点**：`web/src/components/HealthBanner.tsx`、`web/src/components/SidebarParts.tsx`（`DomainScopeBar` 告警角标）、`web/src/components/StatusPanel.tsx`、`web/src/components/status/StatusOverviewTab.tsx`、`web/src/components/status/StatusSchedulesTab.tsx`、`web/src/components/status/StatusLogsTab.tsx`、`web/src/components/status/useLogInventory.ts`、`backend/src/logs.rs`。
- **API 锚点**：
  - `GET /api/health`：返回 `200`，`{"ok": true, "time": "<RFC3339>"}`。
  - `GET /api/overview`：返回 `200`，包含 `health`、`sync_status`、`daemons`、`schedules`；不含日志内容。
  - `GET /api/schedules`：返回 `200`，返回当前调度配置与 `event_state`。
  - `GET /api/logs/sources`、`GET /api/logs/read`、`GET /api/logs/bundle`：日志源清单与近 7 天计数、日志读取、诊断包（未知日志源返回 `400`）。
  - `GET /api/settings/runtime` & `GET /api/settings/info`：返回 `200`，返回运行态基础信息。
- **DOM / 行为锚点**：
  - Demo 模式下访问 `/` 与打开「设置 → 运行状态」三个子 Tab 均正常渲染；不存在真实外部采集器错误时顶部不误报阻塞型错误横幅，日志排障区可切换日志源、按级别/关键词过滤、导出诊断包且无控制台报错。

---

## 7. 远程访问（手机配对）

### 入口
- **设置 → 远程访问（`remote`）**：`RemoteAccessPanel`（`web/src/components/settings/RemoteAccessPanel.tsx`）。默认关闭。
- **安卓客户端（`mobile/`）**：GitHub Releases 发布独立开源密钥签名的 `Zeno-*-android-arm64.apk`（Android 13+ / `arm64-v8a`），也支持本地自签构建（`mobile/scripts/build-apk.sh` → `mobile/dist/zeno.apk`），不上架。

### 预期行为
- **开关与地址**：没有连接地址时不能开启；地址优先用已保存的，否则自动填入检测到的 Tailscale 名称。开关即时生效，无需重启。端口只在非默认或出错时显示。
- **Tailscale 检查**：未安装、未登录、未运行、未转发时各给一步操作，转发命令只供复制，Zeno 不代为执行；全部就绪后收成一行。地址与本机 Tailscale 名称不一致、或 Funnel 已开启时提示。
- **配对（`RemotePairingDialog`）**：先选权限再生成二维码，10 分钟内有效且只能用一次；手机配对成功后弹窗自动关闭；关闭弹窗即作废二维码。二维码中的密钥不以文字出现在页面里。
- **设备**：显示名称、权限、最近使用与添加时间；撤销需二次确认，手机立即断开，已在运行的任务继续。

- **手机端**：扫码配对；待处理列表、任务与任务组详情、批准与拒绝、对话授权；展开折叠屏时左右双栏。主题色跟随控制台，深浅色跟随手机。打开 App 和每次批准都要指纹或锁屏密码；较长的任务说明展开后才能批准；内容有更新时要重新查看。
- **手机通知**：只写类型（如“有任务待批准”），不含标题和内容；事项处理后自动消失；断网、休眠、重启后补收。连接页显示送达记录。

### 验证锚点
- **API 锚点**（只在控制台端口）：`GET /api/remote`、`GET /api/remote/tailscale` 返回 `200`；`POST /api/remote/config`、`/pairing`、`/pairing/cancel`、`/devices/revoke`。同样的路径在远程端口一律返回 `404`。
- **DOM / 行为锚点**：开启后 `127.0.0.1:3723` 开始监听，关闭后几秒内停止监听；只有本页可见时才轮询。
