# 待办的消息卡片

> **English summary:** An open to-do with a source message is shown as a message card: who asked for what, where it stands, the code the agent has changed, up to three actions a click starts in the to-do's session, and a reply draft when the answer is already known. The card is written again when the to-do gets new messages or a turn of its session ends. An action has a short label and a complete instruction; one about code names its repository and files that git has really found, and works in that repository. `backend/src/intake/triage/todo_cards.rs` writes the cards in the background with tool-less calls; `backend/src/data/todo_card.rs` stores them outside the to-do's markdown. Nothing is ever sent, and a click never counts as the owner's own words. The document below is in Chinese.

> 状态：已实现（2026-12-28）。
> 本文件不含任何凭据或个人数据；示例均为占位。

## 1. 数据

- 每个工作区一个文件 `state/todo_cards/<domain>.json`，按待办 id 存卡片。待办的 markdown 不变，也不知道卡片的存在。
- `lead`（发送人、会话、时间、消息 id、飞书会话链接）来自来源消息，不经过模型。`body`、`actions`、`reply_points` 由模型写，`written_at` 是写成的时间。
- 文件带 `version`。格式变了就不读旧文件，所有卡片重写一遍，不做兼容。
- `todo_card.rs` 只管存取；`triage/todo_cards.rs` 决定何时写并写出内容，其下 `replies.rs` 判断主人是否已回复，`code.rs` 找文件，`api.rs` 是读取接口。
- 待办被删除或工作区不存在时，卡片一起清掉。合并工作区后，卡片在目标工作区重写。

## 2. 什么时候写、什么时候重写

- `zeno-server` 每 30 秒看一次待办、卡片、会话、配置和同步状态，有变化才跑一轮；没有变化时每 10 分钟一轮，只为到期的重试。分拣不等它，待办先出现，卡片随后补上。
- 每张卡片记着写它时的依据（`basis`）：待办的文字和详情、来源消息、会话最近一轮的状态。下面任一项变了就重写：
  - 待办改了文字；
  - 分拣把新消息记到了这条待办上；
  - 会话跑完了一轮。
- 会话正在跑或有消息排队时不重写，等它结束，并且安静 3 分钟后再写：主人常会接着说，每次重写都要调用模型。还没有卡片的待办不等。会话自己写回待办的进展行不算变化。
- 重写期间主人点了动作，就丢掉这次写的结果，等那一轮结束再写。
- 重写时材料里多出：后来的消息、主人让 Zeno 做过什么、最近一轮的结果、实际改动的仓库和文件。
- 只写未完成、有来源消息的待办，新的优先。每轮最多 20 条，每个工作区一次调用最多 6 条。
- 调用前先记次数。同一依据失败后隔 10 分钟、1 小时、6 小时再试，共 4 次；依据变了重新计数。
- 停用 AI 引擎或关掉自动分拣时不写卡片，只更新「已回复」和清理。演示模式不运行。
- 提示词里只有本工作区的待办、消息、记忆和仓库；结果过密钥打码和域守卫。用量记为 `todo_card`。

## 3. 可点的动作

- 最多 3 个。`text` 是按钮上的短句（中文不超过 30 字、英文不超过 80 字），`prompt` 是点击后发出的完整指令：背景、做到哪一步、做什么、交付什么、不要做什么。点击前可以展开看。
- 还没开始过的待办至少有一个动作，点一下就能开始，不用输入。模型没给出可用的，就放一个通用的「帮我处理这条待办」。已经有会话的，没有下一步就不放。
- 过长、重复，或带有合并、推送、发布授权的直接丢掉，不截断。
- 点击时服务端按 id 取卡片里存的 `prompt` 发送，先标记已用，所以连点只会开始一轮。id 由内容算出，卡片重写后旧按钮会失效，不会误发别的内容。会话正在运行时排队，从队列撤回后可以再点。
- 这些话记为 `via: "card"`：不算主人亲口说的，不进习惯学习，也不放开 `git push`。卡片重写后仍然如此（`sent`）。

### 图片和文件

- 第一次开始时，会话带上来源消息里的图片和文件，以及附近的截图（规则见 [task-sessions.md](task-sessions.md) §11.9）。
- 图片和文件由后台提前下载：每次写卡片的依据变了就取一遍，会话正在跑时也取。飞书下载失败的，隔 5 分钟以上再次用到时重试。未完成待办附近的文件不会被过期清理。
- 已有会话时，再点动作会补上这个会话还没有的图片和文件，包括后来发的，和之前没取到的。这一步只读本机已有的，不等下载。排队的动作在真正发出时才去找，所以等待期间发来的也算。
- 主人在开始前移除过的不再带上（`removed_inputs`）。
- 控制台输入框里已经贴好的附件跟着一起发，文字留在输入框里。正在修改某条消息时，框里的附件属于那条消息，不带。
- 主人自己打字发消息时不自动补，只发框里的附件。

### 仓库和文件

- 要看代码或改代码的动作，模型从本工作区登记的仓库里选一个，并给出几个要找的词。
- 程序在该仓库里用 git 按这些词查文件名和内容。含全部词（至少 2 个）的文件不超过 4 个时直接用它们；否则再让模型从找到的文件里挑最多 4 个。模型不能写出没找到的文件，所以列出来的路径都存在。
- 仓库路径和文件由程序接在 `prompt` 后面，不靠模型转述。
- 点击后会话直接在这个仓库的独立工作树里开始；这条待办在这个仓库里已有会话就接着用，没合并的改动都在里面；没有就新开，并带上之前的结论。
- 卡片上另有「已改动」一栏，列出会话真正改过的仓库和文件，来自 git，不经过模型。

## 4. 现成的回复

只有同时满足这些条件才起草：对方在等答复、材料里已有答案（`reply_points`，其中的链接和数字要能在材料里找到）、「自动写回复草稿」已打开、主人还没回复、待办没有别的草稿。成文走 [reply-voice.md](reply-voice.md) 的同一步骤，失败就不保存。

卡片重写后，上次为卡片写的草稿如果没人动过就跟着改，新卡片不需要回复时就撤掉；改过、复制过或丢弃过的不动。草稿只供复制，Zeno 不会发送。

## 5. 「你已回复」

由规则判断，不用模型。主人自己的消息要晚于对方最近一次提问，并且满足任一条：

- 引用这条待办的消息，或在它的话题里回复；
- 在同一会话里（群聊和单聊一样），并且分拣把它记到了这条待办上。

单聊里随便说一句不算。对方之后又问了新问题，就恢复成未回复。是否完成仍由分拣决定。邮件没有这项判断。
