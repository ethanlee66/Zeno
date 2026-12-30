# T3 Code 执行器插件（`zeno-runner-t3`）

> **English summary:** `zeno-runner-t3` is a `zeno-runner-v1` plugin around the command line of [T3 Code](https://github.com/pingdotgg/t3code) (`t3`), so Zeno's task sessions can run as T3 Code threads. It is built with the backend but not shipped with the app. Threads, follow-ups and status use the `t3` command; `t3` cannot stop a run, so `stop` asks the local T3 Code server directly, with a one-minute credential that is revoked right after. The model list is read from files T3 Code keeps for itself. A T3 Code update may therefore shorten that list or break `stop` (Zeno then says so), not break running work. The document below is in Chinese.

安装与使用见 [coding-runners.md](../coding-runners.md#t3-code)（[中文](../zh-CN/coding-runners.md#t3-code)），协议见 [coding-runners.md 设计文档](coding-runners.md)。

## 1. 定位

T3 Code 自己管理线程、worktree 和多家模型供应商。它和别的外部编排器一样，只通过 `zeno-runner-v1` 接入；主程序不认识 T3 Code，也不随安装包附带这个插件。插件放在本仓库，是为了直接复用后端的配置读取、环境变量清理与数据结构，也作为外部插件协议的一个完整例子。

代码：`backend/src/engines/t3_runner/mod.rs`、`backend/src/engines/t3_runner/stop.rs`、`backend/src/bin/zeno-runner-t3.rs`；端到端测试 `backend/tests/t3_runner.rs` 用假的 `t3` 和假的 T3 Code 服务跑完整个协议。

## 2. 协议映射

| `zeno-runner-v1` 子命令 | 做什么 |
|---|---|
| `manifest` | 返回 `id: "external:t3"`，声明自行管理 worktree、支持跟进、模型目录与外部打开，`supports_read_only: false`；`worktree_root` 为 T3 Code 的 `worktrees` 目录 |
| `models` | 汇总 T3 Code 中启用的供应商实例与模型（见第 4 节） |
| `start` | `t3 thread start --json`；仓库还没登记为项目时，先 `t3 project add` 再重试一次 |
| `status <id> --messages <N>` | `t3 thread show --json`，归一化为 `running` / `idle` / `completed` / `failed` / `cancelled`：`preparing` 等启动阶段算 `running`，`interrupted` 与 `rolled_back` 算 `cancelled`。`N` 最多 200 |
| `send <id>` | `t3 thread send --json` |
| `stop <id>` | 中止线程当前的运行（见第 4 节）；没有运行时直接成功。确认运行已经结束才返回 `{"ok": true}` |
| `open` | `t3 app <工作目录>`，在 T3 Code 桌面端打开 |

线程在等主人回答或批准时（`pendingRequestCount` 大于 0），状态仍是 `running`，`status` 另外返回 `waiting_for_owner: true` 和线程链接；怎么显示由 Zeno 决定，回复文字保持原样。

会话以 T3 Code 自己的权限设置运行，Zeno 看不到它的沙箱，所以「允许问 Zeno 派活」默认关闭。`t3` 也没有只读选项，所以插件不声明 `supports_read_only`；问 Zeno 处于「逐项确认」模式（默认）时，Zeno 会在调用插件的 `start` 或 `send` 之前拒绝。

`t3` 只是向运行中的 T3 Code 发请求，它的环境变量到不了线程里的 Agent，所以插件不传 `ZENO_BIND_*`；线程里也没有 `zeno_*` 工具，没有 `git push` 锁。Zeno 会在提示词里如实写明（`runners::is_external`，对所有外部执行器一样）：不提锁，但保留「主人点名才能合并、推送、发布」的规则，并说明没有工具时怎么做。

`start`、`send`、`status` 与 `stop` 需要 T3 Code 正在运行。

## 3. 配置

都在 `config/runtime.json`，全部可选：

| 键 | 含义 |
|---|---|
| `task_runner.runners.t3.bin` | `t3` 的路径；默认在 PATH 与常见安装目录中查找 |
| `task_runner.runners.t3.base_dir` | T3 Code 的数据目录；默认取环境变量 `T3CODE_HOME`，再默认 `~/.t3`。设置后也会作为 `--base-dir` 传给 `t3` |
| `task_runner.runners.t3.models` | 模型列表里要补充的模型：`{"<实例 id>": ["<模型 id>"]}` |

## 4. 对 T3 Code 内部接口的依赖

### 4.1 模型列表

T3 Code 没有列出模型的命令，所以 `models` 只读地读取它自己保存的文件。这些文件不是公开接口，格式可能随版本变化：

| 文件 | 用途 |
|---|---|
| `<数据目录>/userdata/settings.json` | 启用的供应商实例、默认模型 |
| `<数据目录>/caches/<实例 id>.json` | T3 Code 向供应商询问后保存的模型与推理强度选项（优先使用） |
| `<数据目录>/userdata/model-manifest.json` | 没有上一项时的备用模型目录 |
| `~/.codex/models_cache.json`、Pi 的 `models.json` | 没有缓存时，补全 Codex 与 Pi 的模型 |

文件缺失或读不懂时跳过，不报错；Antigravity 还有一份写在代码里的备用列表，可能过时。格式变化的后果是列表变短，此时可以用 `task_runner.runners.t3.models` 补上；启动、跟进与状态只依赖 `t3` 命令。

### 4.2 停止

`t3` 没有停止命令，所以 `stop` 直接向运行中的 T3 Code 服务发送它自己的界面所用的 `run.interrupt`：

1. `t3 thread show` 读出 `activeRunId`；为空说明没有运行，到此结束，不申请凭据。
2. 从 `<数据目录>/userdata/server-runtime.json` 的 `origin` 得到服务地址。不是本机地址（`127.0.0.1` 或 `localhost`）就拒绝，凭据不离开这台电脑；请求也不走代理、不跟随跳转。
3. `t3 auth session issue` 申请一个 1 分钟有效、只有 `orchestration:read` 与 `orchestration:operate` 权限的凭据。
4. `POST /api/auth/websocket-ticket` 换取一次性票据，用它连接 `/ws`，发送 `orchestration.dispatchCommand`。
5. 无论成败，用 `t3 auth session revoke` 撤销凭据。
6. 再读 `t3 thread show`，最多约 5 秒，直到这次运行结束；仍在运行就算失败。T3 Code 拒绝停止、但运行其实已经结束时算成功。

凭据和票据只在内存里，不写入日志、报错、命令行参数或文件。每次停止都重新申请，不保存长期凭据：长期凭据要有地方存放、会过期，泄露后别人能一直操作 T3 Code；而停止很少用到，多一次申请只要不到一秒。

`server-runtime.json`、票据接口和 WebSocket 消息格式（`orchestrationProtocol=2`）都不是公开接口。T3 Code 更新后如果变了，后果是停止失败：Zeno 会告诉主人任务可能还在运行、请到 T3 Code 里停止，原因写进日志，不会误报「已停止」。整个过程不超过 Zeno 给 `stop` 的 15 秒。

## 5. 已知限制

- `t3` 按不带扩展名的文件名查找，只在 macOS 与 Linux 上有效；Windows 需要用 `bin` 写明路径，未经测试。
- 不能只读运行：问 Zeno 处于「逐项确认」模式时不能用 T3 Code。
- 没有 Zeno 的工具：T3 Code 是默认执行器时只干活，问 Zeno 仍由内置引擎回答（`chat/engine_pref.rs` 的 `default_pref`），否则派不了活，也就没有子话题。
- 线程等待回答或批准时，Zeno 只能显示「等你处理」，要到 T3 Code 里处理。
- 停止依赖 T3 Code 的内部接口（见 4.2），T3 Code 更新后可能失效。
- 线程里没有 Zeno 的工具，也没有 `git push` 锁：能否推送只靠提示词里的规则和 T3 Code 自己的权限设置。
- 插件的报错信息目前只有中文。
