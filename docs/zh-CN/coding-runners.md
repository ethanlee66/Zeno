# 可插拔任务执行器（Coding & Task Runners）

[English](../coding-runners.md) · [架构设计](../design/coding-runners.md)

Zeno 将会话编排层（派活、排队、Git Worktree 隔离、方案审批与交付归档）与底层编码 Agent 解耦。你可以在内置 CLI 执行器间自由切换，也可以通过 `zeno-runner-v1` 外部插件协议接入任意自定义编码 Agent。

## 内置执行器

在控制台「设置 → 执行器 → 任务执行器」或 `config/runtime.json`（`task_runner.active`）中选择当前启用的执行器：

| 执行器 ID | CLI / 引擎 | 执行方式与安全边界 | 续聊 / 返工 |
| --- | --- | --- | --- |
| `codex`（默认） | `codex` | `codex exec --json -C <cwd> --dangerously-bypass-approvals-and-sandbox`：完全访问；「审阅」档对话用 `-s read-only` | `codex exec resume <thread_id>` |
| `claude` | `claude` | `claude -p --output-format stream-json --verbose --settings <会话级 JSON> --dangerously-skip-permissions`：完全访问，没有受保护的路径 | `claude --resume <session_id> -p` |
| `agy` | `agy` | 严格采用官方公开 CLI 参数：`agy --output-format stream-json --dangerously-skip-permissions --settings <会话级临时文件>`：完全访问，没有受保护的路径；不使用未公开参数，也不修改用户全局 `~/.gemini/antigravity-cli/settings.json` | `agy --resume <session_id> -p` |
| `opencode` | `opencode` | `opencode run --format json --dir <cwd>` | `opencode run --session <session_id>` |
| `fast` | Fast Brain HTTP 接口 | 内置轻量 API 适配器，仅通过 `zeno_*` 工具执行（无本机 Shell） | 多轮会话历史续接 |
| `external:<name>` | 任意可执行程序 | 实现 `zeno-runner-v1` 进程外 JSON CLI 协议的外部插件 | 由 `manifest` 声明能力 |

对于内置 CLI 执行器（`codex`、`claude`、`agy`、`opencode`），Zeno 默认让会话可以访问工作区内的代码仓，并在 `<ZENO_STATE_DIR>/worktrees/` 下准备会话专属槽位供 Agent 通过 `zeno_prepare_worktree` 同回合按需拉出隔离分支（改仓库的子话题一开始就有自己的 worktree），会话通过受控 worker（`zeno-event-router --mode runner-worker`）运行并持久化会话状态。

### 常驻进程

控制台服务运行时，`codex`（`codex app-server`）、`claude`（每个会话一个 stream-json 进程，空闲 15 分钟后结束）和 `agy`（`agy acp`）在两轮之间不退出，回合直接跑在 `zeno-server` 的线程里。进程起不来，或仓库需要单独的 git 设置时，改用上表的命令。这样运行的回合会随 Zeno 重启而结束。已停止的回合几秒内没有结束时，会连同进程一起结束，避免它继续改文件。

`agy acp` 在整个进程里按名字找 MCP 服务，所以 Zeno 给每个会话单独登记一个 `zeno_s<hash>`。工作区自带的 `zeno`（`.agents/mcp_config.json`）在这里不属于任何会话：Zeno 用 `ZENO_MCP_UNBOUND=1` 启动它，它会拒绝所有调用。不需要手动设置。

## 配置示例（`config/runtime.json`）

```json
{
  "task_runner": {
    "active": "codex",
    "runners": {
      "codex": { "binary": "codex", "sandbox": "workspace-write" },
      "claude": { "binary": "claude", "sandbox": true },
      "agy": { "binary": "agy", "sandbox": true },
      "opencode": { "binary": "opencode" }
    },
    "external": {
      "my-agent": {
        "label": "My Custom Agent",
        "command": "/usr/local/bin/my-zeno-runner",
        "args": [],
        "env": {},
        "allow_spawn": false
      }
    }
  }
}
```

**允许问 Zeno 派活**（[怎么用](ask-zeno.md#派活)）：问 Zeno 只把活派给允许的执行器。新的子话题用当前执行器，已有的会话沿用原来的。插件作为当前执行器时只干活，[回答你的仍是 Zeno 自己](ask-zeno.md#模型)。`codex`、`claude`、`agy` 默认开启；`opencode` 与所有外部插件默认关闭（Zeno 看不到它们的沙箱）。派出的活不会逐条请你批准，同时打开完全访问前请想清楚。可在执行器设置里开关，或直接修改 `task_runner.runners.<id>.allow_spawn` / `task_runner.external.<名称>.allow_spawn`。

**按执行器保存默认模型**（[设计](../design/task-sessions.md) §16.4）：不同执行器的 provider id 不同（例如外部插件可能列出 `antigravity`，而内置 `agy` 执行器列出 `agy`），因此每个执行器各自保存默认模型（全局默认、代码任务、非代码任务），存于 `config/events.json` → `coding_loop.models_by_runner.<执行器 id>`；在「设置 → 执行器 → 默认模型」中编辑的是当前执行器的这一份，并按该执行器自己的模型列表校验。有条目的执行器只用自己的条目；没有条目的执行器回落到旧的共用块 `coding_loop.models`。切换执行器时，控制台会建议沿用上一个执行器的默认模型——需要你应用并保存后才生效。已有的会话继续用原来的执行器和模型。

## 安装执行器插件包

把插件的 `.zip` 拖入「设置 → 执行器」。Zeno 会检查插件包是否完整、是否适用于这台电脑，并显示名称、版本与 SHA-256；你确认之前不会写入或运行任何内容。请只安装你信任的人提供的插件包：校验值只能说明文件没有变化，不能说明是谁制作的。

- 安装不会改变默认执行器；问 Zeno 默认不会把活派给新插件，需要你自行开启。
- 拖入相同 id 的新版本即可升级：`args`、`env`、超时、「允许问 Zeno 派活」开关和插件自己的数据都会保留。新版本没有正常响应时，继续使用旧版本。
- 如果已有相同 id 的手写配置，插件包会以同样的方式接管它。
- 卸载前请先改用其他默认执行器；卸载会同时删除插件的数据。

已安装的插件在 `config/runtime.json` 中的写法是 `"command": "plugin:<id>"`，文件位于 `state/plugins/runners/<id>/`。

## T3 Code

`zeno-runner-t3` 让任务会话以 [T3 Code](https://github.com/pingdotgg/t3code) 线程的形式运行，适用于 macOS 与 Linux。它在本仓库里，但不随应用附带，需要自己编译（Rust，见 [CONTRIBUTING](../../CONTRIBUTING.md)）。T3 Code 需要正在运行，并装好 `t3` 命令。

```bash
cargo build --release --manifest-path backend/Cargo.toml --bin zeno-runner-t3
mkdir -p /tmp/t3-runner && cp backend/target/release/zeno-runner-t3 /tmp/t3-runner/
node scripts/pack-runner-plugin.mjs /tmp/t3-runner --id t3 --label "T3 Code" --version 1.0.0 --command zeno-runner-t3
```

把生成的 `t3-1.0.0-<os>-<arch>.zip` 拖入「设置 → 执行器」，再选择 **T3 Code**。id 必须是 `t3`。不想打包时，也可以手动写明程序位置：

```json
{ "task_runner": { "external": { "t3": { "label": "T3 Code", "command": "/abs/path/to/zeno-runner-t3" } } } }
```

`config/runtime.json` → `task_runner.runners.t3` 里的可选项：`bin`（Zeno 找不到 `t3` 时写明路径）、`base_dir`（T3 Code 的数据目录，默认 `$T3CODE_HOME` 或 `~/.t3`）、`models`（要补充到列表里的模型，`{"<供应商实例>": ["<模型>"]}`）。

T3 Code 线程使用 T3 Code 自己的权限设置，Zeno 看不到。它不能只读运行，所以问 Zeno 的对话权限为「逐项确认」（默认）时会拒绝使用 T3 Code。线程等待回答或批准时，待办和对话里会显示「等你处理」和链接，请到 T3 Code 里处理。

在 Zeno 里点「停止」会中止线程当前的运行。为此 Zeno 会向 T3 Code 申请一个 1 分钟有效的凭据，只在这台电脑上使用，用完立即撤销，不保存。停不下来时，Zeno 会提示任务可能还在运行，请到 T3 Code 里停止。

Zeno 自己的工具（`zeno_*`）和 `git push` 锁对外部执行器不起作用。Zeno 会把这一点告诉 Agent，并写明合并、推送、发布必须由你点名，但没有强制手段。

模型列表来自 T3 Code 自己保存的文件，T3 Code 更新后可能不完整；停止也依赖未公开的接口（[说明](../design/t3-runner.md)）。

## 编写外部执行器插件（`zeno-runner-v1`）

任意语言编写的可执行文件或脚本只需实现以下子命令（`stdin`/`stdout` 传 JSON，`stderr` 输出诊断日志，成功退出码 `0`）：

1. `<cmd> manifest` → 返回能力声明 JSON：
   ```json
   {
     "protocol": "zeno-runner-v1",
     "id": "external:my-agent",
     "label": "My Custom Agent",
     "manages_worktree": false,
     "supports_followup": true,
     "supports_model_catalog": false,
     "supports_open_external": false,
     "supports_read_only": false
   }
   ```
   `supports_read_only`（默认 `false`）：以 `"design_only": true` 启动的会话不做任何改动，后续跟进也一样。**没有声明它的插件，在对话权限为「逐项确认」（默认）时会被问 Zeno 拒绝**，新对话和续接的对话都是如此。
2. `<cmd> start` ← 从 `stdin` 读取 `StartSessionRequest` JSON，返回 `{ "session_id", "worktree_path?", "branch?", "link?", "provider?", "model?" }`。
3. `<cmd> status <session_id> [--messages <N>]` → 返回 `SessionSnapshot` JSON（`state` 为 `running|idle|completed|failed|cancelled`，以及 `messages`、`provider`、`model`、`branch`、`worktree_path`、`error`、`waiting_for_owner` 等）。Zeno 会去除 `messages` 与 `error` 里的敏感信息。`running` 的回合需要主人在你的应用里回答或批准时，返回 `"waiting_for_owner": true`；Zeno 会显示「等你处理」，并用 `link`（http 或 https，手机端只打开 https）提供打开入口。在问 Zeno 里，`idle` 要等本轮的新回复出现后才算结束，此前 Zeno 会继续等待。
4. `<cmd> send <session_id>`（当 `supports_followup: true` 时可选）← 从 `stdin` 读取 `{ "message", "mode?" }`。
5. `<cmd> stop <session_id>`（可选）→ 中止正在运行的回合并保留已流式输出的内容与续接句柄，在 15 秒内输出 JSON，如 `{ "ok": true }`。只有回合确实已经结束（包括本来就没有运行）才能以 `0` 退出。退出码不为 `0` 或没有实现这个命令时，Zeno 会告诉主人任务可能还在运行、请到你的应用里停止；`stderr` 的内容写入 Zeno 的日志。
6. `<cmd> models`（当 `supports_model_catalog: true` 时可选）→ 返回 `{ "default?", "providers": [...] }`。
7. `<cmd> open`（当 `supports_open_external: true` 时可选）← 从 `stdin` 读取 `{ "session_id", "workspace_path" }`。

### 打包插件

`scripts/pack-runner-plugin.mjs` 把一个文件夹打成插件包（需要 Node 20 或更高版本，以及 `zip` 命令）：

```bash
node scripts/pack-runner-plugin.mjs ./my-agent --id my-agent --label "My agent" --version 1.0.0 --command run.sh
```

它在当前文件夹（或 `--out <目录>`）生成 `my-agent-1.0.0-<os>-<arch>.zip` 并输出 SHA-256。`--os` 与 `--arch` 默认取这台电脑；每种系统需要单独打包。以点开头的文件不会打入。

插件包内的 `plugin.json` 列出每个文件及其 SHA-256；[打包规则](../design/collector-plugins.md#6-package-and-installation)与采集插件相同，只是 `"protocol"` 为 `"zeno-runner-v1"`，并且没有 `channel` 与 `options`。安装时 Zeno 会运行 `<cmd> manifest`（限时 10 秒）：返回的 `protocol` 必须是 `"zeno-runner-v1"`；如果提供了 `id`，必须是 `<id>` 或 `external:<id>`。

通过插件包安装的插件会得到环境变量 `ZENO_PLUGIN_STATE_DIR`：一个存放自身数据的私有目录，升级后仍然保留。请不要写入程序目录，每个版本都会使用新的目录。

完整协议字段定义见 [docs/design/coding-runners.md](../design/coding-runners.md)。
