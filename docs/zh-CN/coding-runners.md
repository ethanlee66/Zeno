# 可插拔任务执行器（Coding & Task Runners）

[English](../coding-runners.md) · [架构设计](../design/coding-runners.md)

Zeno 将任务会话编排层（审批卡片、Git Worktree 隔离、先出方案评审、验证闭环、自动返工与交付归档）与底层编码 Agent 解耦。你可以在内置 CLI 执行器间自由切换，也可以通过 `zeno-runner-v1` 外部插件协议接入任意自定义编码 Agent。

## 内置执行器

在控制台「设置 → 任务会话 → 任务会话执行器」或 `config/runtime.json`（`task_runner.active`）中选择当前启用的执行器：

| 执行器 ID | CLI | 执行方式与安全边界 | 续聊 / 返工 |
| --- | --- | --- | --- |
| `codex`（默认） | `codex` | `codex exec --cd <cwd> --sandbox workspace-write --json`（先出方案阶段使用 `--sandbox read-only`） | `codex exec resume <thread_id>` |
| `opencode` | `opencode` | `opencode run --format json --dir <cwd>` | `opencode run --session <session_id>` |
| `agy` | `agy` | 严格采用官方公开 CLI 参数：`agy -p --output-format stream-json --mode <plan\|agent> --settings <会话级临时文件>`，不使用未公开参数，也不修改用户全局 `~/.gemini/antigravity-cli/settings.json` | `agy --resume <session_id> -p` |
| `external:<name>` | 任意可执行程序 | 实现 `zeno-runner-v1` 进程外 JSON CLI 协议的外部插件 | 由 `manifest` 声明能力 |

对于内置 CLI 执行器（`codex`、`opencode`、`agy`），Zeno 自行在 `<ZENO_STATE_DIR>/worktrees/<repo-slug>/<session-id>/` 下管理隔离 Git Worktree，并通过受控后台 worker（`zeno-event-router --mode runner-worker`）运行并持久化会话状态。

## 配置示例（`config/runtime.json`）

```json
{
  "task_runner": {
    "active": "codex",
    "timeout_secs": 1800,
    "runners": {
      "codex": { "bin": "codex", "sandbox": "workspace-write" },
      "opencode": { "bin": "opencode" },
      "agy": { "bin": "agy", "sandbox": true }
    },
    "external": {
      "my-agent": {
        "label": "My Custom Agent",
        "command": "/usr/local/bin/my-zeno-runner",
        "args": [],
        "env": {}
      }
    }
  }
}
```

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
     "supports_design_mode": false,
     "supports_model_catalog": false,
     "supports_open_external": false
   }
   ```
2. `<cmd> start` ← 从 `stdin` 读取 `StartSessionRequest` JSON，返回 `{ "session_id", "worktree_path?", "branch?", "link?", "provider?", "model?" }`。
3. `<cmd> status <session_id> [--messages <N>]` → 返回 `SessionSnapshot` JSON（`state` 为 `running|idle|completed|failed|cancelled`，以及 `messages`、`provider`、`model`、`branch`、`worktree_path` 等）。
4. `<cmd> send <session_id>`（当 `supports_followup: true` 时可选）← 从 `stdin` 读取 `{ "message", "mode?" }`。
5. `<cmd> models`（当 `supports_model_catalog: true` 时可选）→ 返回 `{ "default?", "providers": [...] }`。
6. `<cmd> open`（当 `supports_open_external: true` 时可选）← 从 `stdin` 读取 `{ "session_id", "workspace_path" }`。

完整协议字段定义见 [docs/design/coding-runners.md](../design/coding-runners.md)。
