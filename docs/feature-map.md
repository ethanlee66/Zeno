# Zeno Console Feature Map

> 从真实用户视角梳理 Zeno 控制台的核心用户路径，为日常改动自检、运行时巡检（`scripts/verify-runtime.mjs`）和回归验收提供统一地图。
> 维护原则：只记录真实存在的入口、行为与验证锚点；每当控制台新增核心路径、重命名设置分区或调整关键接口时，同步更新本文。

## 使用方式

1. **改代码前**：按改动范围定位受影响的路径与不变量（尤其是单空间隐身、工作区归属、人机审批门禁、只读接口语义）。
2. **改代码后**：先运行 `node scripts/verify-runtime.mjs` 对隔离 `--demo` 实例做首页与核心只读 API 巡检；涉及前端 UI 或交互变更时，追加 `--browser` 执行无头浏览器零报错巡检并查看临时截图，再对照下文锚点核对改动路径。

---

## 1. 首次引导（Onboarding 与 Demo 横幅）

### 入口
- **自动触发**：首次访问控制台首页 `/` 时，若 `GET /api/config` 返回 `first_run: true` 且 `demo: false`，同时浏览器 `localStorage["zeno.welcome.dismissed"] !== "1"`，自动弹出 `WelcomePanel`（`web/src/components/Onboarding.tsx`）。
- **手动重开**：在「设置 → 常规（General）」中触发重新打开欢迎向导（`onReopenWelcome`）。
- **演示模式横幅**：以 `zeno-server --demo` 启动时，`GET /api/config` 返回 `demo: true`（`GET /api/overview` 亦返回 `demo: true`），控制台主区域顶部展示 `DemoBanner`，且不自动弹出 `WelcomePanel`。

### 预期行为
- 用户可在 `WelcomePanel` 顶部切换界面语言（`zh-CN` / `en`），在「用账号登录（`claude` / `codex` / `agy`）」与「Fast Brain（API / Ollama）」两种引擎模式之间切换；没装的 CLI 可一键下载并登录，支持探测可用性与保存 API Key（Keychain / 环境变量名）。
- 保存引擎配置后立即关闭引导并落到可用的 Today 视图——默认内置 `personal` 池无需预先建域即可使用。
- 已完成初始化（存在 `config/domains.json` 或 `config/brain.json`）后，`first_run` 变为 `false`，并自动清理本地 `zeno.welcome.dismissed` 标记。
- Demo 模式下所有外部采集器默认关闭、AI 自动分拣暂停，不触碰真实用户数据目录（数据位于隔离临时目录 `$TMPDIR/zeno-demo`）。

### 验证锚点
- **源码锚点**：`web/src/App.tsx`（`setupFlags` / `welcomeOpen` / `isDemo`）、`web/src/components/Onboarding.tsx`（`WelcomePanel`、`DemoBanner`）、`backend/src/knowledge/demo.rs`（`is_demo`、`is_first_run`）。
- **API 锚点**：
  - `GET /api/config`：返回 `200`，包含布尔字段 `demo`、`first_run` 与字符串 `locale`。
  - `GET /api/brain`：返回 `200`，包含 `config` 与 `providers` 列表。
  - `GET /api/brain/connect`：返回 `200`，`engines` 依次为 `claude`、`codex`、`agy`，各含 `installed`、`signed_in`、`running`、`failed`；同名 `POST {id, cancel?}` 开始或取消下载与登录，仅控制台端口可用。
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
- **队列分层与筛选**：按待你接手（Zeno 处理完/失败的待办；看过也保留，直到完成、延后、继续追问或通过右侧详情顶栏「移回待办」放回常规列表）、Zeno 处理中（running）、待办（合并原进行中与普通待办）三层组织列表；支持按紧急度（`urgency`）、优先级（`priority`）和工作区（`domain`，单空间模式及单个工作区视图下自动隐藏，按工作区/优先级时直接平铺组头不嵌套）分组；支持关注过滤（逾期/今日）与 `#tag` 标签过滤。
- **行内 Todo 工作台（`TodoWorkbenchPane`）**：宽屏右侧分栏、窄屏抽屉展示选中 Todo 的完整上下文，包含：
  - 来源证据（`SourceEvidence`），点击可拉起 `MessageContextDrawer` 查看同域原消息上下文（`GET /api/message/context`）。
  - 合并提示卡（`MergeHintCard`），仅提示关联提交已合入，不自动关闭待办或外发消息。
  - 附件条（`TodoAttachmentStrip`）与预览弹窗（`FilePreviewDialog`，`GET /api/todos/attachments`、`GET /api/files/preview`）。
  - 交付物与草稿面板（`TodoResultsPanel`）：顶栏右上角按钮展开 / 收起，展开后不挡输入、点别处不会自动关闭；有新文件或草稿更新时按钮亮点；没有交付物和草稿时不显示。
  - 行内外发草稿区（`TodoDraftSection`），遵循「所有外发先拟稿、人工确认后再发」红线。草稿按主人平时的语气改写，下方一行小字（`DraftVoiceNote`）说明参考了哪些消息，或标明这是未改写的 AI 原稿（`docs/design/reply-voice.md`）。
  - 行内 Agent 会话线程（`ZenoSessionThread` + `SessionComposer`），从当前 Todo 所属工作区开始，需要时可以查阅和处理其他工作区。一条待办只有一段会话：问 Zeno 派来的活接在同一处，消息标「Zeno 代发」。
  - 代码变更（`ChangesButton` + `web/src/changes`，`docs/design/code-changes.md`）：会话改过代码时，顶栏出现「变更 N」，会话末尾有一行「查看变更」，点了打开独立窗口（`/changes.html`，浏览器里是弹出窗口）。窗口左边按仓库列文件树，可筛选；右边是选中文件的差异，可在编辑器、终端或访达打开工作树；只读，合并和推送仍要在会话的输入框里说。同时只有一个变更窗口，看另一个会话时换成它。
  - 下一句建议（`SessionNextInput`）：agent 停下后显示预测的下一句，点击即发送，也可先改再发；需要主人决定时改为列出事项。合并、推送、发布只有主人点名才放行，否则会话内 `git push` 被锁住（`docs/design/owner-habits.md`）。
  - 记忆列表（`MemoryPanel`，设置 → 记忆与技能 → 记忆）：按含义分组（待你裁决、约定与偏好、承诺、Zeno 知道的事），可按组筛选；点一行展开来源、日期与编辑 / 归档；全库历史、显示已归档、批量拆分到实体页在「⋯」菜单。
  - 学到的习惯（同一列表「约定与偏好」里标「自动学到」的行）：每晚从主人在待办会话里打的字学习，直接在该工作区的新会话生效；展开可看依据的原话，可一键撤销或恢复；默认工作区的习惯列在「全局」下，停用的习惯在「已归档」组。`GET /api/memory/habits`、`POST /api/memory/habits`（`{domain, id, action: undo|restore}`）。
- **空态与完成反馈**：勾选完成、延后、改截止时间时通过 `todo_versions` 乐观锁防止并发覆盖，冲突时返回 `409` 并带最新列表回刷。

### 验证锚点
- **源码锚点**：`web/src/components/TodayCockpit.tsx`、`web/src/components/TodayQueueParts.tsx`、`web/src/components/todo-workbench/TodoWorkbenchPane.tsx`、`web/src/components/QuickAddDialog.tsx`、`web/src/components/GlobalSearchDialog.tsx`、`web/src/components/MessageContextDrawer.tsx`。
- **API 锚点**：
  - `GET /api/overview`：返回 `200`，包含 `todos`（按域聚合的数组）、`todo_versions`、`todo_workbenches`、`merge_hints`、`demo`。
  - `GET /api/sessions/next_stats`：返回 `200`，按域返回预测下一句的回应数与命中数（`domains.<id>.answered` / `hits`）。
  - `GET /api/todos/card`：返回 `200` 与 `card`（没有时为 `null`）；`todo_workbenches.<域>.<id>.card_rev` 变化时重新读取。点动作走 `POST /api/sessions/send` 的 `card_action`（`docs/design/todo-card.md`）。
  - `GET /api/domains`：返回 `200`，包含当前生效的工作区清单（`--demo` 下为 `work` / `side` / `personal`）。
  - `GET /api/outbox`、`GET /api/todos/attachments`、`GET /api/message/context`：只返回所请求工作区的数据。
- **DOM / 行为锚点**：
  - Demo 模式下 Today 队列非空，切换 `queue` / `snoozed` / `done` 与点击任意待办行可正常展开右侧工作台，无运行时报错或白屏。

---

## 3. Ask Zeno 对话、派活与选择题

### 入口
- **全页模式**：点击左侧导航「Ask Zeno」切换 `view === "ask"`（`AskZenoWorkspace mode="page"`）。
- **全局抽屉模式**：任意页面按 `Cmd/Ctrl+J`（或移动端顶栏入口）唤起 `AskZenoDrawer`（`AskZenoWorkspace mode="drawer"`），支持一键展开到全页。
- **上下文带入**：从 Todo 工作台、全局搜索快捷提问或设置引导（`conversationalSetupRequest`）带预设提示词进入对话。

### 预期行为
- **多会话与流式运行**：左侧 `SessionRail` 用「对话 / Bot」两个标签切换普通对话和小队（`sessionTabs.ts`）：打开什么就切到它所在的标签，没显示的那个标签有事时带一个点；打开 Ask Zeno 是一个空白的新对话。列表支持未读角标、运行中状态、待审批提示，子话题缩进显示在来源对话下（见第 5 节）。飞书机器人写进固定的一个对话（`main`），它和别的对话一样按时间排列，可以改名、置顶、删除，删除后下一条消息会重新建立；发送消息走 `POST /api/chat/ask` SSE 流，页面刷新或重连后通过 `POST /api/chat/attach` 从 `after_seq` 续播同一运行日志；运行中支持排队（`/api/chat/queue`）与支持引擎的实时引导（`/api/chat/steer`）；排队消息可原位修改、移动、立即发送（`/api/chat/queue/update`、`/move`、`/send_now`）；已发送的消息可修改后重发（`/api/chat/ask` 带 `rewind: {seq, created_at}`，该消息及其后的内容会移除）。
- **引擎与权限控制**：顶部 `EnginePicker` 切换聊天引擎、模型与推理强度（`EffortSlider`），并可配置对话权限模式。
- **派活**：主人点名的事由 Zeno 用 `zeno_dispatch` 派出，有待办的进那条待办的会话，没有的新开子话题，不自动建待办。说得笼统时先列清单并附多选题；批量删除、装软件、改系统或线上配置先说明再问。飞书、Webhook 与汇报回合不能派活。
- **汇报**：派出的活结束后回来源对话汇报，2 分钟内前后结束的合并，每条只报一次。主人自己在子话题里发起的轮次不汇报。来源对话有没结束的子话题时不能删除；已经不在了的，汇报到飞书机器人写入的那个对话。
- **小队（`web/src/components/ask/crews/`）**：在列表的「Bot」标签里，组长是一个对话；默认收起，队员在组长旁边站成一排（`CrewLineup`），状态画在队员身上，并写出最要紧的那个，箭头展开成每人一行；标签顶部的「新小队」新建。组长页和队员页都有「对话 / 资料」切换，资料改了才出现「保存」。新建组长选形象、名字、仓库，加队员只选形象和名字（`NewBotDialog`）；职责在队员的聊天里说（`MemberTalk`），或由组长用 `zeno_crew` 写入，都立即生效。队员在做完的活里学到的「经验」列在它的资料里（`MemberNotes`，没有时不显示），可以逐条删除，立即生效。组长的引擎会话变长时自动换新，它写给自己的「交接」列在组长的资料里（`LeadHandover`，只读，没有时不显示）。小队可以有几个仓库：主仓库不变，其他的在组长的资料里加减（`CrewRepos`，只列本工作区登记的 Git 仓库），或让组长加。队员可以是只排查的，单独的排查和别的活同时进行。组长回复里的派活行显示队员的形象和名字，没通过的步骤写「没通过」。最新一件活做完并通过后，组长最后一条回复下有「提 PR」和「看改动」，动了几个仓库时每个一行；「提 PR」确认后，把一句固定的话经 `/api/sessions/send` 发给最后在那个仓库改代码的队员，推送仍由原有的放行规则判断。规则见 [crews.md](design/crews.md)。
- **转到后台**：运行中回复顶栏的按钮，停下当前回复并立即转成派活；关联了未完成待办就进那条待办，否则新开子话题。
- **选择题与方案面板（`QuestionPanel`）**：显示在输入框上方，可收起。单选点一下即发；多选（`zeno-choice` 的 `multi: true`）勾选后点「开始 N 条」；可以自己写或两样一起；数字键 1–9 在输入框没有焦点时有效；多个问题一次一个。子话题「等你定」时显示方案面板，选项固定为「批准，按方案做」「换个思路」「先放着」，打字写「批准」不算批准。
- **富交互卡片（`AskMessageRow`）**：
  - `ChoiceCard`：选择题答过后在原回复里留一行结果。
  - `HtmlViews`（`web/src/components/html-view/`）：agent 用 `zeno_show_html` 展示的 HTML 页面，直接显示在回复里，自动适应高度，可放大、看源码；点带 `data-reply` 的选项只填入输入框，不发送。页面在沙箱 iframe 中运行，不能联网，也读不到控制台。待办会话共用。
  - 回复里的本机图片（`ReplyPictures.tsx`、`utils/replyImages.ts`）：`![说明](路径)`，以及单独成行或跟在「标签：」后面的图片链接，直接显示为图片，点开可放大、翻看同组图片；句子中间、表格和标题里的仍是文件标签，网络图片从不加载。回复存下时，后端把图片复制进该会话的附件（`backend/src/data/chat_attachments/reply_images.rs`），记录里只有 `images: [{src, id}]`，没有按路径读文件的接口；原图已不在的显示「图片已失效」。旧回复在服务启动时补一次。待办会话与手机端共用同一套规则（`web/tests/shared/reply-images.json`）。
  - `DraftCard`：受控外发草稿审阅卡（批准/编辑/丢弃），同样显示语气来源。
  - `PermissionCard`：工具调用权限审批卡。
  - `SourceSetupCard`：对话式信源配置引导卡。
  - `SubagentGroup`：这条回复派出的子话题与实时状态，点开进入子话题页；可停止、重试，等你定的点「看方案」。
  - 旧对话里的任务卡片、任务组和子任务显示为只读的一行（`legacyRows.ts`），点开是它的会话。
- **语音输入（录音转写）**：「问 Zeno」、待办会话与子话题的输入框提供麦克风录音按钮（点击开始/停止、录音中红点计时、转写中 loading 态及「问 Zeno」里可选「转写后自动发送」，待办会话只填入输入框），快捷键 `⌘⇧D`（Windows/Linux 为 `Ctrl+Shift+D`）按住说话、点按切换、`Esc` 取消。转写在 macOS 26 及以上优先由本机完成（`zeno-speech`），不可用、失败或录音为 webm 时改用 `gemini-api` CLI，每次都提示「本次使用云端转写」；转写失败时保留录音，可重试或丢弃。手机端输入框有同样的麦克风按钮（按住说话、点按切换、移开松手取消），录音由电脑转写，结果只填入输入框。没有任何转写引擎时，按钮、快捷键与快捷键列表里的说明都不出现；装了 `gemini-api` 但用不了时，控制台的按钮变灰并写明原因。Demo 模式下不出现，也不访问本机凭据。
- **附件与分享**：支持拖拽/选择图片与文档上传（`POST /api/chat/attachments/<session_id>`，文档以 `sandbox` 下载提供、不内联执行脚本）及多选消息生成分享图。回复下的按钮（`composer/ReplyActions.tsx`：复制、存到 Obsidian、分享为图片）和多选（`ask/useShareSelection.ts`、`ask/SelectableRow.tsx`）与待办会话、子话题页共用；会话的消息由 `session/useSessionShare.ts` 提供：选择期间跟随会话更新，选中的消息被撤回时结束选择，正在写的回复不能选。选择期间输入框只是隐藏，进行中的录音会停下并照常转写进输入框。

### 验证锚点
- **源码锚点**：`web/src/components/ask/AskZenoWorkspace.tsx`、`web/src/components/AskZenoDrawer.tsx`、`web/src/components/ask/useAskZeno.ts`、`web/src/components/ask/AskMessageRow.tsx`、`web/src/components/ask/QuestionPanel.tsx`、`web/src/components/ask/useQuestionDock.ts`、`web/src/components/ask/usePlanDock.ts`、`web/src/components/ask/SubagentGroup.tsx`；后端 `backend/src/work/dispatch/`、`backend/src/ask/chat_followup.rs`。
- **语音源码锚点**：`web/src/components/voice/VoiceControls.tsx`、`web/src/components/voice/useVoiceRecorder.ts`、`web/src/components/voice/dictation.ts`、`web/src/components/voice/microphone.ts`、`web/src/components/voice/voiceStore.ts`、`web/src/components/voice/voiceApi.ts`、`web/src/components/voice/dictationKeys.ts`、`web/src/components/voice/dictationShortcut.ts`、`backend/src/engines/voice/`、`desktop/native/zeno-speech/main.swift`、`mobile/src/voice/`。
- **API 锚点**：
  - `GET /api/chat/sessions`：返回 `200`，列出当前会话摘要；每个话题带 `children`（子话题，字段见第 5 节）。
  - `GET /api/crews`：返回 `200` 与 `crews`；`POST /api/crews/save` 新建（`{repo, workspace, name?, logo?}`，没有队员），`POST /api/crews/amend`（`{id, name?, logo?, brief?, other_repos?: [路径], members?: [{id?, name?, logo?, duty?, kind?}], remove?}`）加减队员和其他仓库（`other_repos` 是完整的列表），只改写明的字段，`POST /api/crews/delete`（`{id}`）删除。`GET /api/crews/talk?id=&member=` 返回和队员说过的话，`POST /api/crews/talk`（`{id, member, text}`）说一句：更新职责，是活就派出并返回 `child_id`；模型没答好返回 `502`（`crew_talk`），什么都不记。`GET /api/crews/notes?id=&member=` 返回队员的经验 `notes`（`{id, at, text}`，从旧到新），`POST /api/crews/notes/forget`（`{id, member, note}`）删一条并返回剩下的，已经没有的也返回 `200`。`GET /api/crews/handover?id=` 返回组长的交接 `handover`（`{at, text}`，没有或已作废时为 `null`）。会话列表里，组长带 `crew`（其中 `deliveries` 为可交付的那件活，每个有改动的仓库一项，没有时为空），队员的子话题带 `member`。
  - `GET /api/chat/spawns?session_id=&run_id=`：返回 `200` 与 `children`，一次回复派出的活，按派发顺序；`state` 为派发的原始状态。
  - `POST /api/chat/dispatch`（`{nonce, items}`）：只供本机 `zeno-mcp` 调用，逐项返回 `results`；被拒绝的项 `state` 为 `refused` 并带 `reason`，工作区冲突时带 `candidates`。回合未登记或派活已暂停返回 `400`。
  - `POST /api/chat/handoff_session`（`{session_id}`）：转到后台，返回 `dispatch`；没有进行中的回复返回 `409`（`no_active_run`），不能派活返回 `409`（`dispatch_refused`）。
  - `GET /api/chat/engines`：返回 `200`，返回可用聊天引擎与模型目录。
  - `GET /api/html_view?session=<id>&title=<标题>&at=<时间>`：返回 `200` 与 `page`；没有对应页面时 `page` 为 `null`。
  - `GET /api/chat/main/history?before=<YYYY-MM:行号>&limit=<n>`：返回 `200`，只读返回 `main` 窗口之前的归档消息（默认 30、最多 100 条，旧的在前）与 `next_before`（没有更早消息时为 `null`）；游标格式错误返回 `400`。
  - `POST /api/chat/session/rename`：`{id, title}` 重命名对话（1–60 字，不改变更新时间）；空标题返回 `400`，回复进行中返回 `409`（`code: busy`）。
  - `POST /api/chat/session/pin`：`{id, pinned}` 置顶或取消置顶对话，回复进行中也可以，不改变更新时间；`pinned` 不是布尔值返回 `400`，对话不存在返回 `404`。会话列表的每一项带 `pinned`。
  - `GET /api/voice/status`：返回 `200`，报告转写 `stt` 的 `available`、`provider` 及不可用原因（不暴露密钥；`--demo` 下 `available: false`，并带 `demo: true`）。已配对的手机可读。
  - `POST /api/voice/transcribe`：接收 ≤ 12MB 音频（`webm`/`ogg`/`wav`/`m4a`）转写为文本，返回实际使用的 `provider`（`apple` / `gemini-api`），本机优先却由云端转写时带 `cloud_fallback: true`；临时文件即用即删。已配对且有操作权限的手机可用。
- **DOM / 行为锚点**：
  - 有转写引擎时输入框显示麦克风按钮；没有引擎时不显示，输入框布局不变；`gemini-api` 用不了时按钮变灰并写明原因。
  - 切换到 Ask Zeno 视图或按下 `Cmd/Ctrl+J` 打开抽屉时，建议提示词、会话侧栏与输入框正常渲染；无引擎配置时明确提示而不崩溃。

### 定时任务
- **入口**：左侧导航「定时任务」（`view === "schedules"`，`web/src/components/schedules/SchedulesPage.tsx`），或在对话里让 Zeno 用 `zeno_schedule` 设置。
- **行为**：每个任务有固定的话题（`session_id`），到点由 `zeno-server` 以主人的身份在该话题运行一轮；错过的时间补跑一次；话题正忙时稍后再试；一次性任务运行后自动停用；选定的模型不可用时改用默认模型。对话里的消息下方标「定时任务」，不能修改重发。定时运行中只能查看、不能增删改定时任务。删除任务保留话题。
- **源码锚点**：`backend/src/data/scheduled_tasks.rs`（记录、下次时间）、`backend/src/work/scheduled.rs`（接口与对话工具）、`backend/src/ask/scheduled.rs`（执行）、`web/src/components/schedules/`。
- **API 锚点**（手机不可用）：`GET /api/scheduled-tasks` 返回 `200` 与 `tasks`；`POST /api/scheduled-tasks/save`、`/enable`、`/run`、`/delete`；内容或时间无效返回 `400`，任务不存在返回 `404`，话题正忙时立即运行返回 `409`（`busy`）。`POST /api/chat/schedule`（`{nonce, action, …}`）只供本机 `zeno-mcp` 调用。

---

## 4. 数据源与工作区设置

### 入口
- **快捷键与侧栏**：按 `Cmd/Ctrl+,` 或点击左侧栏底部「设置」打开 `SettingsModal`（`web/src/components/SettingsModal.tsx`）。每个设置页的子 Tab 栏（`SettingsTabBar`，`[data-settings-tabs]`）固定在滚动区顶部，切换子 Tab 后内容回到顶部。
- **分区导航**：
  - **数据源（`sources`）**：数据源连接、微信隐私/分流规则、Obsidian 笔记库与工作区都在这一页；存在多个工作区时，分区名显示为「数据源与工作区」。

### 预期行为
- **单空间零配置隐身**：当仅存在 1 个工作区时，控制台全局隐藏域筛选器、域徽标与按域分组；「数据源」页不显示工作区标签栏、归属工作区选择器与微信路由编辑，仅在页面最底部展示引导说明、「新建工作区」与「回复要求」按钮（后者打开该空间的设置弹窗）。
- **工作区标签栏（多工作区）**：`全部 | 各工作区 | +`，标签是同一份草稿上的范围筛选（`scope`），有未保存改动的标签显示琥珀色圆点。
  - **全部**：连接卡片按工作区分组（点组标题跳到该工作区标签），随后是完整的微信卡片（跨工作区匹配顺序与测试工具只在这里）与所有工作区的 Obsidian 配置。
  - **工作区标签（`WorkspaceTab.tsx`）**：依次为工作区卡片（编辑弹窗里可填「回复要求」，对该工作区的回复草稿生效）、该工作区的数据源、微信分流规则、Obsidian 与本地仓库；尚未保存的工作区不显示 Obsidian。
  - **本地仓库（`RepoParts.tsx`）**：已登记仓库（`config/repos.json`）随整页草稿增删改，可设置文件夹、名称、用途、关键词、远程仓库、修改方式与归属工作区，验证设置原样保留；同一个仓库可以登记在多个工作区。只在数据源目录里扫描到的仓库（`GET /api/domains/repos`）只读列出，可一键登记。每晚记忆整理后由 `backend/src/learning/repo_learning.rs` 自动登记主人做过事的仓库并写上用途；主人改过的用途和移除的仓库不再动。单空间时直接显示在页面上。
- **数据源一级化（`SourcesConfigPanel`）**：
  - 支持新增 `feishu`、`wecom`、`github`、`cnb`、`gitlab`、`dingtalk`、`slack`、`mail` 等连接器，自动探测本机 CLI 与 Keychain 凭据状态（`GET /api/sources/discover`）。
  - **Slack**：连接弹窗与问 Zeno 的设置卡片都给出 3 步指引和「创建 Slack 应用」链接（`collector-schema.json` 的 `setup_url`，应用信息已预填），粘贴 User OAuth Token 即可；同一工作区可接多个 Slack。只读，见 [design/slack-source.md](design/slack-source.md)。
  - 多工作区模式下支持将连接器分配或迁移至指定工作区（在连接的配置弹窗中操作，已保存连接迁移需二次确认），并管理微信路由规则与敏感会话黑名单（`deny_chats` / `mention_only_chats`）。
  - **微信 AI 智能分类（`WechatAutoClassifyDialog`，纯逻辑在 `autoClassify.ts`）**：微信卡片「工作区分流规则」顶部的「AI 智能分类」按钮（`[data-wechat-auto-classify]`）打开二级弹窗，先说明会发送什么，点「开始分析」才发请求；「参考最近消息」默认关闭。结果分批返回，可「分析下一批」；只默认勾选把握较大的归类和已拉黑规则的清理，拉黑、仅 @我、通用规则和「没有匹配」的清理都要手动勾选。实际去向与所选不同时在该行提示（`[data-auto-classify-conflict]`），连带影响到没选的会话时在底部提示（`[data-auto-classify-collateral]`）。「停止」、关闭弹窗或离开页面会同时停掉后端的 AI 引擎；没应用就关闭，建议过的会话下次会再出现。点「应用到草稿」写入统一草稿，由主人点「保存」落盘。
  - **微信采集插件（`wechat.plugin`）**：微信卡片的「采集插件」标签中拖入插件包（zip）安装：先校验（系统与架构、文件清单与 SHA-256），弹窗显示名称、版本与校验值，点「安装」后才解包并运行 `manifest` + `check`，再显示状态、提示、可复制的命令与插件选项；拖入新包即升级，新版本不可用时保留旧版本；可「重新检测」「卸载」。未安装时不能开启，对话工具不能安装或设置它。插件消息经过同一套黑名单、脱敏与分流后写入，ID 为 `wx3:<数字>` 或 `wx4:<数字>`（由插件包决定，升级时不能改变）；会话的别名也按黑名单判断，但不在任何地方显示。插件可选支持：待办或任务卡引用消息时取回文件与图片（`fetch`，浏览列表时不启动插件）、`zeno_search_wechat` 实时搜索（`search`，失败时改搜已采集的消息）、提供要监视的文件以便几秒内同步；启用后最近会话列表来自插件（`recent_chats_source: "plugin"`），只随同步更新：保存插件设置或点列表的「刷新」会先同步一次微信，列表上会显示上次同步的失败原因。
- **工作区管理与合并（工作区标签顶部的卡片）**：
  - 新增/编辑工作区时校验 ID 规则与保留字；修改默认工作区或删除工作区均通过 `ConfirmDialog` 二次确认，删除支持 Toast 撤销。
  - 非默认且已保存的工作区支持通过 `WorkspaceMergeDialog` 合并到任何其他工作区。
- **统一草稿与保存栏（`ConfigDraftProvider`）**：整页（所有标签）共用一份草稿与一个保存栏，Obsidian 卡片单独保存；仅在存在未保存修改或保存报错时显示底部 `ConfigSaveBar`（无脏改时隐藏）；侧栏与设置分区显示未保存圆点提示。

### 验证锚点
- **源码锚点**：`web/src/components/SettingsModal.tsx`、`web/src/components/settings/SettingsTabBar.tsx`、`web/src/components/settings/ConfigDraftProvider.tsx`、`web/src/components/settings/SourcesConfigPanel.tsx`、`web/src/components/settings/WorkspaceTab.tsx`。
- **API 锚点**：
  - `GET /api/config`：返回 `200`，包含 `domains`、`connections`、`collector_schema`、`reserved_ids`、`usage`。
  - `GET /api/rules`：返回 `200`，返回微信路由与隐私规则。
  - `GET /api/wechat/chats`：返回 `200` 与 `{ok, chats: [{chat_name, chat_type, last_at}], source, plugin}`，供设置页搜索选择会话；不限于最近 14 天，从新到旧，同名只留最新一条，不含没有名称的会话；包含已屏蔽的会话，只给控制台使用。`source` 为 `plugin` 或 `null`（没有可用来源，列表为空）。
  - `POST /api/wechat/routing/suggest`：接收 `{run_id, include_messages, scope, exclude_chats, draft_domains, draft_routing, draft_policy}`，按草稿（工作区、规则、隐私策略）给未归类会话出建议，不写配置，记录用量（`kind: "wechat_route"`）。已保存策略或草稿策略屏蔽的会话都不发送（插件给出的会话别名也会比对；同名会话有一个被屏蔽就都不发送）。返回 `suggestions`、`pattern_suggestions`（`matched_chats` 为会命中的全部未归类会话）、`cleanup`（只在会话列表完整时给出）、`reviewed_chats`、`remaining`、`unanswered` 等；`analyzed_chats` = 建议数 + `kept_default` + `unanswered`。同一数据目录同时只跑一个，新的会取消旧的。错误：`400`（`single_workspace` / `ai_unavailable` / `invalid_draft`，后者写明哪一项无效）、`409`（`cancelled`）、`502`（模型出错或返回无法解析）。
  - `POST /api/wechat/routing/suggest/cancel`（`{run_id}`）：停止对应的分析并结束 CLI 子进程，返回 `200` 与 `{ok, cancelled}`；先于分析请求到达也有效。
  - `GET /api/wechat/plugin`：返回 `200` 与 `{ok, installed}`（未安装时为 `null`）。
  - `POST /api/wechat/plugin/inspect`（插件包原始字节，`application/octet-stream`）：只校验，不写入、不运行；`POST /api/wechat/plugin/install?sha256=` 安装主人确认过的同一个包；不合格的包返回 `400` 与原因。
  - `POST /api/wechat/plugin/test`（`{options}`）：返回 `200` 与 `{ok, check, error}`，不改变同步状态与断点；`POST /api/wechat/plugin/uninstall`：插件开启时拒绝。
  - `GET /api/sources/discover`：返回 `200`，返回本机 CLI/环境探测结果。
- **DOM / 行为锚点**：
  - 打开设置弹窗切换到「数据源（`sources`）」后，「全部」标签（`[data-workspace-tab="all"]`）可见连接器卡片（`[data-connection-card]`）与微信源区块（`[data-wechat-source]`），切到某个工作区标签（`[data-workspace-tab="<id>"]`）可见工作区卡片（`[data-domain-card]`），且 `Esc` 关闭弹窗正常、无控制台报错。

---

## 5. 子话题、会话详情与执行器

### 入口
- **话题列表**：Ask Zeno 左侧 `SessionRail` 中，来源对话下缩进的子话题（`ChildTopicRows.tsx`）。
- **回复里的状态行**：`SubagentGroup` 中的任意一行。
- **待办**：Today 右侧工作台里的会话；子话题页的「打开待办」跳到这里。
- **会话运行详情**：会话线程里的详情入口打开 `SessionDetailDrawer`。
- **设置入口**：「设置 → 执行器（`coding`）」，含「通用设置」与「会话工作区与清理」两个标签。

### 预期行为
- **子话题列表**：状态为排队中、处理中、等你定、有结果、已完成、失败、已停止。来源话题展开时全部列出，全部完成并看过后自动折叠；折叠时汇总状态点。待办的子话题带「待办」标记，同一待办只出现在最近派它的话题下。主人在待办里自己发起、Zeno 没派过的会话不列出。
- **子话题页（`ChildTopicPage`）**：复用 `ZenoSessionThread` 与 `SessionComposer`，可排队、插话、停止、续接。顶部有标题、来源话题链接、「停止」、失败后的「重试」；改过代码的有「会话 / 变更」切换；待办的有「打开待办」，没有待办的有「存成待办」。工作目录清理后只能查看。
- **移除与删除**：「从列表移除」只隐藏，会话和待办都保留，再次派活时重新出现。删除来源话题时，确认框写明各有几条：已结束的子话题一起从列表移除，未结束的移到「问 Zeno」下继续运行。
- **并发**：Zeno 派出的活同时最多运行 `max_running` 个（默认 3，范围 1–10），其余排队；主人自己发的消息不受限。目标会话正忙时，指令排在它当前一轮之后，不打断。重启时正在启动的不会自动重发。
- **方案审批**：只出方案的会话写完后显示「等你定」。批准必须带读取时的 `plan_hash`，方案变过返回 `409` 并要求重看。批准不包含推送、合并、发布；Zeno 代发的话也不会放开 `git push`，要主人在那个会话里亲口说。
- **归属**：每个子话题记在一个工作区下，依次看 Zeno 指明的、目标仓库登记的、来源话题所属的；仓库登记在多个工作区又定不下来时，先问主人。来源话题属于哪个工作区不限制能派到哪里。Git 仓库一律使用独立 worktree，未登记的也一样。
- **会话详情与交付物（`SessionDetailDrawer` + `TaskDeliveryPanel`）**：通过 `GET /api/proposals/session/stream`（SSE）订阅运行快照与工具步骤，降级轮询 `/api/proposals/session/events`。结束后展示总结与产物清单，下载走 `/api/deliverables/<domain>/<proposal_id>/<index>`（按工作区与索引强校验并强制 `Content-Security-Policy: sandbox`）。
- **设置 → 执行器（`CodingLoopPanel`）**：执行器选择与插件包、每个执行器的「允许问 Zeno 派活」、默认模型、「并发与排队」（同时运行上限、暂停派活、运行与排队数）、「干完活自动写回复草稿」；第二个标签是工作树清单（`WorktreeInventory`）。
- **已删除**：审批卡片、任务组、自动起草、按工作区全自动。新消息只变成待办，附一张消息卡片。

### 验证锚点
- **源码锚点**：`web/src/components/ask/ChildTopicPage.tsx`、`web/src/components/ask/ChildTopicRows.tsx`、`web/src/components/ask/childTopics.ts`、`web/src/components/ask/usePlanApproval.ts`、`web/src/components/SessionDetailDrawer.tsx`、`web/src/components/TaskSessionSections.tsx`、`web/src/components/CodingLoopPanel.tsx`、`web/src/components/CodingLoopRunnerSection.tsx`、`web/src/components/plugins/`（插件包拖放、确认与安装）、`web/src/components/WorktreeInventory.tsx`；后端 `backend/src/work/dispatch/`、`backend/src/work/sessions/`、`backend/src/work/proposals/design.rs`。
- **API 锚点**：
  - `GET /api/chat/child?id=`：返回 `200` 与 `child`、`dispatches`（新的在后）；不存在返回 `404`。`child` 含 `id`、`parent_chat`、`kind`（`todo` / `session`）、`title`、`domain`、`todo_id`、`proposal_id`、`state`（`queued` / `running` / `needs_owner` / `completed` / `failed` / `stopped`）、`reason`、`unseen`、`created_at`、`updated_at`。
  - `POST /api/chat/children/seen`、`POST /api/chat/children/hide`（`{id}`）、`POST /api/chat/children/rename`（`{id, title}`，1–60 字；待办的子话题返回 `400`）。
  - `POST /api/chat/dispatch/stop`（`{id}`，派发 id）：等待的直接停，排队的撤回，运行中的停止；已结束或正在启动返回 `409`。
  - `POST /api/chat/dispatch/retry`（`{id}`）：只用于 `failed` / `not_started` / `stopped`，按原指令再派一次；其他状态返回 `409`。
  - `POST /api/sessions/send`、`GET /api/sessions/queue`、`POST /api/sessions/queue/remove`、`POST /api/sessions/queue/resume`：用 `todo_id` 或 `proposal_id` 指明会话。
  - `POST /api/sessions/queue/update`、`/move`（`{id, to}`）、`/send_now`（`{id}`，引擎支持时插入运行中的一轮，返回 `mode: steered`，否则先停止那一轮）：同样指明会话；消息已发出返回 `404`，`code: not_found`；正在插入的消息不能再改，返回 `409`，`code: steering`。
  - 插入运行中的一轮（`sessions/steer.rs`）：`/api/sessions/send` 带 `steer: true`，适用于 Claude、Codex 与 Fast Brain；引擎收下之前消息一直留在队列最前面，没收下就成为下一条；不能插入时照常排队，`steer_refused` 说明原因。
  - `POST /api/sessions/send` 带 `rewind_turn: N`：移除第 N 轮及之后的内容，再发送新消息；N 为 1 时待办重新开始。运行中、消息已变化或会话不支持时返回 `409`（`run_active` / `rewind_conflict` / `rewind_unsupported`），内容不变。
  - `GET /api/sessions/changes`、`GET /api/sessions/changes/file`、`POST /api/sessions/changes/open`：同样指明会话，目录只从会话记录得出；手机的远程接口不开放。
  - `GET /api/proposals/<domain>/<id>/design`：方案全文与 `plan_hash`；`POST …/design/approve` 必须带 `expected_hash`（缺少返回 `400`，不一致返回 `409`，`code: hash_mismatch`）；`POST …/design/revise`（`{note}`）。
  - `GET /api/proposals`：返回 `200`，返回会话记录；`id=` 只取一条，回执不含 `reference_block`（随任务一起发出的背景原文，只保存在本机文件里）。
  - `GET /api/coding-loop/config`、`POST /api/coding-loop/config`：执行器设置；排队为 `queue: {max_running, paused}`，运行情况为 `queue_status: {waiting, running}`。
  - `GET /api/runners` & `GET /api/runners/models`：返回 `200`，返回已注册执行器与模型列表；通过插件包安装的执行器带 `package`。
  - `POST /api/runners/plugin/inspect`（插件包原始字节，`application/octet-stream`）：只校验，不写入、不运行；`POST /api/runners/plugin/install?sha256=` 安装主人确认过的同一个包，返回执行器列表与 `installed_id`；不合格的包返回 `400` 与原因。
  - `POST /api/runners/plugin/uninstall`（`{id}`）：返回执行器列表；当前默认执行器与手写命令返回 `400`。
  - `GET /api/worktrees`：返回 `200`，返回托管 Git worktree 清单。
  - 已删除：`/api/proposals/session/draft`、`/approve`、`/reject`、`/clone-failed`，`/api/task_groups*`，`/api/auto_mode/*`，`/api/chat/spawn`。
- **DOM / 行为锚点**：
  - 打开「设置 → 执行器」两个标签无报错；子话题页、会话详情抽屉可正常打开关闭，SSE 断连或无活动会话时优雅降级不抛未捕获异常。

---

## 6. 运行状态、健康横幅与日志排障

### 入口
- **顶栏告警角标（`DomainScopeBar`）**：当 `data.health.alerts` 非空时，桌面与移动端顶栏自动显示告警计数按钮（错误为红色、警告为琥珀色），点击弹出告警摘要并支持一键跳入状态面板。
- **设置 → 运行状态（`status`）**：点击侧栏同步/状态区域或「设置 → 运行状态」进入 `StatusPanel`（`web/src/components/StatusPanel.tsx`），包含三个子 Tab：`overview`（运行概览）、`schedules`（定时节奏）、`system`（日志排障）。

### 预期行为
- **健康横幅（`HealthBanner`）**：无告警时返回 `null` 不占位；存在告警时按严重级别排序（`error` 优先于 `warn`），每条告警一张卡片，展示开始时间、前往对应设置页按钮与「忽略」按钮（顶栏告警弹层也支持单条忽略）；忽略只清除当前告警，不会屏蔽后续新失败；没有恢复就再次出现的告警沿用原来的开始时间，不当成新告警重复通知；配置类告警（agy 全局 MCP 未绑定）忽略 7 天后若仍存在会再次提示。AI 引擎告警在用已保存的配置「测试连接」通过、修改或暂停引擎配置、或连续 24 小时无新失败时自动清除；数据源告警在手动同步恢复或停用数据源后立即清除。仅 AI 引擎告警展示最近一次成功运行时间（`brain.last_ok_at`）。
- **状态总览与手动操作（`StatusOverviewTab` / `StatusSchedulesTab`）**：
  - `overview`：顶部摘要条展示健康状态、后台服务数、AI 引擎快捷入口与最近同步时间；按「实时连接服务」与「后台任务与触发器」分组列出守护进程（支持一键跳转对应日志、重启已启用的飞书/企微流服务；未启用的实时服务显示「未启用」），并展示邮箱采集、飞书实时订阅与手动触发同步/新消息分拣试跑/兜底补抓的命令输出预览。
  - `schedules`：配置提醒轮询开关、间隔分钟数、最低提醒级别与免打扰静音时段；存在未保存改动时通过 `statusDirty` 在侧栏和设置导航标红点。
  - `system`（`StatusLogsTab`）：白名单多日志源排障面板，支持「近 7 天错误与警告」跨文件聚合视图、按日志源/级别/关键词（服务端搜索）/行数筛选，加载后停在最新一行。级别由写日志的一方标注；无级别的行不计数，含失败字样时仅弱高亮。Tab 角标为近 7 天错误数。日志中的密钥会掩码；诊断包（`.md`，可复制或导出）另隐藏邮箱与本地路径，且不含聊天内容、待办标题与任务输出。

### 验证锚点
- **源码锚点**：`web/src/components/HealthBanner.tsx`、`web/src/components/SidebarParts.tsx`（`DomainScopeBar` 告警角标）、`web/src/components/StatusPanel.tsx`、`web/src/components/status/StatusOverviewTab.tsx`、`web/src/components/status/StatusSchedulesTab.tsx`、`web/src/components/status/StatusLogsTab.tsx`、`web/src/components/status/useLogInventory.ts`、`backend/src/setup/logs.rs`。
- **API 锚点**：
  - `GET /api/health`：返回 `200`，`{"ok": true, "time": "<RFC3339>"}`。
  - `POST /api/health/dismiss`（`{key}`）：忽略指定运行告警并返回最新告警列表，缺 `key` 返回 `400`；仅对控制台本机端口开放。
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
- **Tailscale 检查与一键转发**：未安装、未登录、未运行、未转发时各给一步操作；Tailscale 已运行但未保存/未转发时提供用户显式点击的「一键开启并配置转发 / 一键配置转发」（执行固定 `tailscale serve --bg <port>`，不开 Funnel，若 Tailnet 尚未开启 Serve/HTTPS 则给出可点击的后台授权链接），同时保留原始终端命令与一键复制；全部就绪后收成一行。地址与本机 Tailscale 名称不一致、或 Funnel 已开启时提示。
- **同一 Wi-Fi 直连（`LanAccessCard`，默认关闭）**：开启后监听 `0.0.0.0:3724`，只收 TLS，只接受内网来源；手机只认二维码里的密钥。卡片显示可用地址和证书指纹；有多个网卡时可选地址；「重置证书」后手机需重新扫码，可同时撤销所有手机。只开直连时不提示安装 Tailscale。
- **公网访问（`TunnelAccessCard`，默认关闭）**：给不能用 Tailscale 的手机。填自己的域名，开启前弹窗说明风险；开启后监听 `127.0.0.1:3725`，由 Cloudflare Tunnel 或自建反向代理转发过来（页面给出本机地址和 Nginx / Caddy 示例）。转发必须带访客地址（`CF-Connecting-IP` / `X-Real-IP`），否则 `403`；同一来源一分钟内 30 次失败后返回 `429`。
- **出码前真连通预检**：监听与转发就绪后自动调用 `POST /api/remote/check` 验证已校验域名经 HTTPS 到达本机远程监听端口（禁跳转、禁代理；本机域名直接连本机 Tailnet IP，不受本机 DNS 与代理 fake-ip 影响）；预检通过后才解锁「添加设备」（直连以监听就绪且有可用地址为准；公网访问用 `{"channel": "tunnel"}` 单独检测，另能识别隧道未连上、被 Cloudflare Access 或防火墙拦下、没带访客地址；开启的每一种都要就绪，二维码包含所有已开启的地址），未通过时明确阻止出码并展示精准原因（DNS、TLS 证书、转发未就绪、Host 不匹配、Funnel 拒绝、代理干扰、超时）与下一步操作。
- **配对（`RemotePairingDialog`）**：打开即自动生成默认全权限二维码，10 分钟内有效（含公网域名时 5 分钟）且只能用一次；权限开关折叠收纳在二维码下方，按需修改后立即作废旧码并重生成；手机配对成功后弹窗自动关闭；关闭弹窗即作废二维码。二维码中的密钥不以文字出现在页面里。
- **设备与客户端引导**：显示名称、权限、最近使用与添加时间；撤销需二次确认，手机立即断开，已在运行的任务继续。无已配对设备时展示 Android APK 获取引导（发布链接；没有时只给本地自签构建命令）。

- **手机端**：电脑在当前 Wi-Fi 里应答过才走直连，否则走 Tailscale 或公网，先用上次通的那条；没发出去的请求会自动换另一条路，发出去过的绝不重发；连接页显示当前走哪条路和证书指纹，证书对不上时提示。扫码配对（精准区分 DNS/未连 Tailscale、TLS 证书、Host/Funnel 403、远程未开启 404、超时、二维码失效等错误）；待处理列表（对话授权与等你定的方案）；话题列表里的子话题，子话题页可看进展、发消息、停止、重试；选择题支持多选和自己写；方案三选一与控制台相同；展开折叠屏时左右双栏。主题色跟随控制台，深浅色跟随手机。每次批准都要指纹或锁屏密码，打开 App 默认离开满 1 小时才要（连接页可改）；输入框里可以选模型和思考强度；较长的方案看过全文后才能批准；方案有变化时要重新查看。旧的任务记录只能查看。
- **手机通知**：只写类型（如“Zeno 回复了”），不含标题和内容；事项处理后自动消失；断网、休眠、重启后补收。连接页显示送达记录。

### 验证锚点
- **API 锚点**（只在控制台端口）：`GET /api/remote`、`GET /api/remote/tailscale` 返回 `200`；`POST /api/remote/config`、`/lan/rotate-key`、`/tailscale/serve`、`/check`、`/pairing`、`/pairing/cancel`、`/devices/revoke`。同样的路径在远程、直连和公网端口一律返回 `404`。
- **DOM / 行为锚点**：开启后 `127.0.0.1:3723` 开始监听，关闭后几秒内停止监听；只有本页可见时才轮询。
- **手机权限**：读子话题（`GET /api/chat/child`、`/api/chat/spawns`）属 `read`；`dispatch/stop`、`dispatch/retry`、`children/*` 与 `sessions/*` 属 `operate`；批准方案与提意见属 `approve`；`POST /api/chat/dispatch` 与 `handoff_session` 不对手机开放。
