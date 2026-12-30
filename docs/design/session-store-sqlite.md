# 会话迁移到 SQLite

> **English summary:** Moves conversation storage from JSON / JSONL files into one SQLite database, `state/zeno.db`, in one migration that covers both Ask Zeno chats and task (runner) sessions. To-dos, memory, config, inbox messages and attachments stay files. The import runs once at start, verifies every session, and then deletes the old files; there is no dual-format layer. Behaviour and HTTP responses stay the same, except for the opaque history cursor. Prerequisite: a bundled SQLite of 3.51.3 or later, because earlier versions have a rare WAL corruption bug with several writers.

> 状态：**方案，未实现**（2026-12-25）。主人已定：聊天和任务会话一次迁完，旧文件和已删除的会话不保留（§9）。
> 依据：现有实现 `chat.rs`、`runners/managed_cli.rs`、`runners/events.rs`、`evidence.rs`、`search.rs`、`domain_merge.rs`。
> 关联设计：[todo-dispatch.md](todo-dispatch.md)、[coding-runners.md](coding-runners.md)、[phase4-merge-api.md](phase4-merge-api.md)。

---

## 1. 结论

- 会话进一个新库 `state/zeno.db`，问 Zeno 聊天和任务会话在同一个版本里一次迁完。
- 启动时自动迁移一次：导入、逐会话核对、提交，再核对一遍，然后直接删除旧文件。
- 这次只换存储，页面和手机端看到的内容不变。
- **不会明显变快。** 现在的数据量还小：全部任务过程约 1.5 万行，用脚本完整解析一遍约 0.12 秒。价值在后面的能力和可靠性。

### 能得到什么

| 现在 | 之后 |
|---|---|
| 每轮聊天结束都重写整个会话文件 | 只插入新消息 |
| 主会话在窗口文件和月归档里各存一份，后补的卡片编号只写进窗口那份 | 每条消息只有一份 |
| 查一次任务状态，要把整个过程记录读一遍 | 按编号只取新增的几条 |
| 记忆整理、预测下一句、工作树页面会逐个打开所有任务会话 | 一条查询 |
| 消息没有编号，靠时间加内容摘要辨认 | 每条消息有固定序号，可以分页、定位 |
| 主会话写入等锁超过 5 秒，系统动态会被丢掉 | 写入只占几毫秒，基本不会等到超时 |

## 2. 范围

| 数据 | 处理 |
|---|---|
| `state/chat_sessions/*.json`、`state/chat/main-*.jsonl` | 进库 |
| `state/runner_sessions/*/` 的 `meta.json`、`messages.jsonl`、`events.jsonl` | 进库 |
| `state/runner_sessions/*/turns/` | **保留文件**。命令行工具按路径读其中的临时配置；`.prompt.raw` 可能含密钥，用完即删，不能进库；日志占了这个目录的大部分体积 |
| `state/chat_queue`、`state/chat_pending`、`state/sessions/queues` | 本次不动，量小且用完即删 |
| `state/sessions/todos` | 已没有代码读写它的记录，迁移时直接删除 |
| 任务卡片、去重记录 | 本次不动，以后单独评估 |
| 待办、记忆、设置、收件箱、附件 | 保留文件 |

`state/search.db` 仍是可以随时删除重建的索引。`zeno.db` 是原始数据，两者不能合并。

## 3. 前置条件：先升级 SQLite

Zeno 目前内置 SQLite 3.50.2。SQLite 官方说明，3.7.0 到 3.51.2 可能存在一个 WAL 模式的损坏问题：多个连接恰好同时写入和整理日志时，数据库可能损坏（[说明](https://www.sqlite.org/wal.html)，3.51.3 修复，3.50.7 有回补）。

官方认为它极少发生。但 Zeno 正好是多个进程同时写，存的又是原始数据，所以：

- 先把 `rusqlite` 升到内置 3.51.3 或更新版本的发行版。具体版本在动手时按源码核对。
- 加一条测试，版本低于 3.51.3 直接失败，防止以后退回去。

它和迁移在同一个版本里上线，但单独提交。现有搜索索引也受益。

## 4. 数据库

### 4.1 表

```sql
-- 聊天
chat_sessions(
  id TEXT PRIMARY KEY, domain, todo_id, title, created_at, updated_at,
  window_start INTEGER,     -- 仅主会话：从这个序号起是当前窗口，之前的是历史
  rev INTEGER,              -- 每次写入加 1
  payload TEXT)             -- 其余字段的 JSON：模型偏好、滚动摘要、原生会话编号等

chat_messages(
  id INTEGER PRIMARY KEY,
  session_id TEXT REFERENCES chat_sessions(id) ON DELETE CASCADE,
  seq INTEGER,              -- 会话内从 1 递增
  payload TEXT,             -- 完整的消息 JSON
  UNIQUE(session_id, seq))

-- 任务会话
runner_sessions(session_id TEXT PRIMARY KEY, rev INTEGER, payload TEXT)
runner_messages(id, session_id, seq, payload, UNIQUE(session_id, seq))
runner_events  (id, session_id, seq, payload, UNIQUE(session_id, seq))

-- Zeno 派出的活（结构版本 2，见 zeno-dispatcher.md §6）
chat_children(id TEXT PRIMARY KEY, payload TEXT)
dispatches   (id TEXT PRIMARY KEY, payload TEXT)

-- 迁移记录
imports(source TEXT, sha256 TEXT, imported_at TEXT, PRIMARY KEY(source, sha256))
```

- **完整 JSON 存在 `payload`。** 时间、角色、渠道、运行编号、任务状态等筛选字段用 SQLite 生成列从中取出并建索引，不另存一份，避免两边不一致。
- **顺序只看 `seq`。** 同一轮的消息时间相同，不能按时间排序。`seq` 在插入的同一个事务里分配。
- **不认识的旧字段原样保留。**
- 结构版本用 `PRAGMA user_version`。库的版本比程序新时，程序拒绝打开，不尝试降级。

### 4.2 连接与写入

- WAL 模式，等锁最多 30 秒，数据库文件权限 0600，打开外键和 `secure_delete`。
- 聊天和任务状态用 `synchronous=FULL`，与现在每次落盘一致。过程事件用另一个 `NORMAL` 连接：断电最多丢最后几条，不会损坏；现在的事件写入本来也不强制落盘。
- 写入用 `BEGIN IMMEDIATE`，事务里只做数据库操作。不调用模型、不读写文件、不启动进程。
- 任务状态不能整份覆盖。`zeno-mcp` 会在运行中途修改工作区信息，因此统一用 `update_meta(id, |m| …)`，在事务里先读再改。它取代 `meta.lock`。
- 写事件失败要记日志。现在是静默忽略。
- 整轮对话的 `chat-<id>.lock` 和队列派发锁保留文件锁。它们要持有几分钟，不能换成数据库事务。

### 4.3 代码位置

新模块 `backend/src/data/session_store/`：`mod.rs`（连接、版本）、`chat.rs`、`runner.rs`、`import.rs`、`export.rs`。其他代码不直接写 SQL。`chat.rs` 已接近行数上限，相关读写函数随迁移移出。

## 5. 各处改动

### 聊天

| 位置 | 改动 |
|---|---|
| `chat.rs` 保存、改名、系统动态、补卡片编号 | 改为插入或更新单行 |
| 主会话压缩 | 摘要仍在事务外生成；提交时确认窗口没变，再移动 `window_start`，不删消息 |
| 删除会话 | 先取得数据库写锁，再进 `with_coord` 检查删除标记，然后提交。保存用同样的顺序，防止删掉的会话被写回来，也避免等锁时卡住其他会话的状态和取消 |
| `/api/chat/main/history` | 游标从 `月份:行号` 改为序号。客户端只是原样传回；升级时还开着的旧页面会收到 400，刷新即可 |
| 会话列表 | 直接查询，去掉 `perf_cache` 的文件头缓存 |
| `search.rs` | 用 `rev` 和已索引的最大 `seq` 判断新增，不再看文件时间。上线后聊天部分重建一次索引 |
| `evidence.rs` | 改为查询。证据编号仍是内容摘要，消息内容必须一字不差，否则记忆里的旧引用会失效 |
| `domain_merge.rs`、`todo_ids_migration.rs` | 见 §5.1 |

### 任务会话

| 位置 | 改动 |
|---|---|
| `managed_cli.rs`、`events.rs` | 状态、消息、事件改走 `session_store` |
| `poll_status`、收据、事件接口 | 按 `seq` 取新增或最后 N 条，不再读全部 |
| 实时推送（SSE） | 每 250 ms 查一次该会话的 `rev`，变了才取 `seq` 之后的事件。网页和手机本来就按 `seq` 取，不用改 |
| `next_input.rs`、`worktrees.rs`、`evidence.rs` | 扫描全部会话改为查询 |

外部 runner 插件通过标准输入输出通信，协议不变。

### 5.1 最容易漏的地方

有几处绕过正常接口，直接扫 `state/` 下的文件。目录不存在时它们当作“没有数据”，**不会报错，只会给出错误结果**：

| 位置 | 漏改的后果 |
|---|---|
| `evidence.rs` 的 `chat_session_meta` | 认不出由外部 Webhook 发起的会话，这是一条安全边界 |
| `domain_merge.rs` 的引用检查 | 仍有会话的工作区被当成空的删掉 |
| `domain_merge.rs` 的合并 | 会话留在已不存在的工作区。改为一个事务完成，事先把受影响的行导出到合并备份（沿用现有的工作区合并备份） |
| `todo_ids_migration.rs` | 把数据库当普通文件逐字节扫描。改为跳过数据库文件，另用查询 |

迁移后在 `check-guardrails.mjs` 加一条规则：`session_store` 之外的非测试代码不得再出现这些旧路径。

## 6. 迁移过程

任何 Zeno 进程第一次打开数据库时检查版本，需要迁移就取得 `state/locks/zeno-db.lock` 执行，其他进程等它完成。这样不依赖各服务的启动顺序。

1. **检查旧进程。** 仍在运行的旧任务进程先发取消并等 30 秒。安装新版本本来就会中断运行中的任务；若仍未退出，本次不迁移并报错。
2. **读取旧文件**，在一个事务里写入：
   - 主会话：先放归档里有、窗口里没有的消息，再按原顺序放窗口消息。同一条两边都有时用窗口那份，它可能多了卡片编号。`window_start` 指向窗口第一条。
   - 事件：重复的 `seq` 从该处起重新编号。实测 14,833 条里有 1 条重复。
3. **逐会话核对。** 从库里读回，与旧文件比较消息数、顺序和完整 JSON。
4. **全部通过才提交。** 聊天和任务会话在同一个事务里，要么都成功，要么都不变。
5. **删除前再核对一遍。** 把 WAL 写回主文件并落盘，用新连接运行 `integrity_check`，再重复第 3 步的比较。
6. **删除旧文件。** 只删除内容摘要与 `imports` 记录一致的文件；`turns/` 不动。删除后不可恢复，需要旧格式时用 §7 的导出。

出现异常时：

| 情况 | 处理 |
|---|---|
| 某个文件损坏或核对不一致 | 整体回滚，旧文件不动。聊天和任务会话页面显示“数据升级失败”及文件名，**不显示空列表**；待办等其他页面照常 |
| 提交后、删除完成前崩溃 | 下次启动按 `imports` 认出已导入的文件，重新核对后继续删除，不重复导入 |
| 残留的旧进程又写出旧文件 | 下次启动发现旧目录重新出现，按消息去重补收一次，再删除 |
| 磁盘空间不足 | 开始前检查，剩余空间少于旧数据的 3 倍时不迁移 |

## 7. 备份、查看与回退

- **不做备份**（主人 2026-12-26 决定）：所有会话在一个文件里，文件一旦损坏无法从 Zeno 内恢复，只能靠系统级备份（如 Time Machine）。
- **查看：** `zeno-runtime sessions-export --id <id>` 导出单个会话，替代直接打开 JSON。
- **回退：** `zeno-runtime sessions-export --legacy --to <目录>` 按旧格式导出全部会话，升级后的新消息也在内。退出 Zeno、放回文件、装回旧版即可。这个命令只在回退时手动使用，平时不会双写。
- **删除会话：** 从数据库里删除，不留副本。

## 8. 测试与上线

**必须有的测试**

- 迁移：正常、空目录、损坏文件、重复事件、归档与窗口不一致、中途崩溃后重来、旧文件重新出现。
- 多进程：两个进程同时写主会话和同一任务会话，不丢消息、序号不重复。
- 删除与保存同时发生，会话不会复活。
- 核对不一致时，一个旧文件都不删。
- §5.1 的每一处各一条，验证数据在库里时结果正确。
- 回退导出后，旧格式解析结果与迁移前一致。
- 直接写旧文件的测试改用统一的造数函数：聊天约 45 处写入，任务会话约 15–20 个测试。

**开发与上线**

1. 在独立分支上依次提交：升级 SQLite、聊天、任务会话、迁移与导出。
2. 复制一份真实数据，在副本上完整跑一次迁移，逐条核对，再导出成旧格式比对。因为旧文件会直接删除，这一步没有全部通过就不安装。
3. 确认没有运行中的聊天和任务，一次安装。
4. 安装后核对会话数和消息数，打开几条聊天和任务会话，各发一条新消息。

## 9. 主人的决定（2026-12-25）

| # | 决定 | 落地 |
|---|---|---|
| 1 | 一次性迁完，不分两步 | 聊天和任务会话在同一个版本、同一个事务里迁移 |
| 2 | 不保留 | 核对通过后直接删除旧文件；已删除的会话不留存 |
| 3 | 不做每日备份（2026-12-26） | 去掉 23:00 的数据库备份 |

派发记录（[zeno-dispatcher.md](zeno-dispatcher.md)）在本次迁移之后上线，直接建表，不需要迁移。

## 10. 迁移后可以做，但不在本次范围

- 引擎出错时保留主人发的那句话。现在这一轮如果失败，且没有建卡片或子任务，整轮都不会保存。
- 手机打开长会话时先取最近几十条，往上翻再加载。
- 任务卡片进库，按状态查询，减少手机每次加载全部卡片。
- 旧任务会话的清理规则。现在它们永久保留。
