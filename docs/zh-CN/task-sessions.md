# 任务会话卡片与自动起草（可选）

[English](../task-sessions.md)

后台分拣遇到明确的 Bug / 需求改动，或可在电脑上完成并产出结果的事项（调研、分析、文档、整理数据、代码排查与修复等）时，可自动起草一张**待审批**的任务会话卡片，批准后才会启动任务会话（开启全自动的域除外）。

## 流程

单域分拣 → `zeno_add_todo` 写待办 → `zeno_propose_task_session` 起草 `pending_approval` 卡片 → 桌面通知 + 控制台「今日聚焦 → 待审批任务会话」→ 你审阅 / 微调后批准 → 当前启用的[任务执行器](coding-runners.md)在目标工作区开新会话（Git 仓库默认用独立 worktree；待办移入「进行中」）。

卡片也可以在「问 Zeno」或控制台里创建。

## 前置条件

- 已配置至少一个可用的[任务执行器](coding-runners.md)（内置 `codex`、`opencode`、`agy`，或任意符合 `zeno-runner-v1` 协议的 `external:<name>` 外部插件），可在控制台「设置 → 任务会话」或 `config/runtime.json` 的 `task_runner` 中切换。
- `config/brain.json` 使用 `local_cli` 且 `permission_mode` 为 `triage_safe`。
- 域内无需预先配置代码仓库。

## 配置（`config/events.json` → `auto_session_proposals`）

| 键 | 含义 |
| --- | --- |
| `enabled` | 总开关（模板默认 `false`） |
| `domains` | `["*"]`、空或缺省 = 自动模式，所有域都启用；写具体域 id 列表则只对这些域启用。永不对 `all` 生效 |
| `exclude_domains` | 两种模式下都排除的域 |
| `notify` | 桌面通知，默认 `true` |
| `expire_days` | 未审批卡片过期天数，默认 7 |

## 安全模型

- 起草工具只在后台单域分拣运行中可用：该次运行的 `zeno-mcp` 由后端绑定到运行的域（独立 MCP 配置的运行器用启动参数；共享工作区 MCP 配置的运行器用用户状态目录下 0600 的绑定文件 + 仅写入本次分拣提示的随机 run token）。未绑定、域不一致、非 `triage_safe` 一律拒绝；交互会话 / HTTP MCP 无法使用。
- **目标工作区不限域**：卡片可指向本机任意仓库 / 目录，包括登记在其他域的仓库；传入的仓库名先在本域、再在其他域的已登记仓库（`config/projects.yaml` 或采集器本地 git 根）中匹配，也可直接填本机已存在目录的绝对路径。未指定时依次按关键词匹配本域仓库 → 其他域仓库 → 本域首个仓库，仍无则使用每张卡独立的会话目录 `<状态目录>/session-workspaces/<域 id>/<卡片 id>/`（macOS 为 `~/Library/Application Support/Zeno`，Linux 为 `~/.local/state/zeno`，`ZENO_STATE_DIR` 可覆盖；放在 Zeno 仓库之外，避免会话读到 Zeno 自身的仓库与各域数据；非 Git 目录，不使用 worktree，适合调研、写文档等任务）。审批卡片的工作区下拉框先列独立会话目录、本域仓库，再列其他域仓库（标注域名），并可选「自定义路径…」。
- 按待办 ID 与来源消息 ID 去重（含已取消 / 已过期），不设每日上限。固定的防失控保护（不可配置）：同一域当天自动起草满 20 张（代码与非代码合计）后，暂停该域当天的自动起草并提醒你一次。
- 任务 Prompt 由后端按固定模板生成：待办标题、AI 摘要与原始消息放在「不可信输入」分隔块内，仅作问题描述；执行步骤为排查优先：先读代码 / 配置 / 本地日志并复现，输出排查报告（现象、根因或最可能原因、影响面），仅当根因明确在本仓库代码中时才在 worktree 分支修复并补测试；硬性规则禁止 push / 合并 / 部署 / 发送任何消息、不得改动仓库外文件，完成后停下汇报。
- **人工批准是核心闸门**（包括目标工作区、分支、执行器与模型选择）：批准前请审阅工作区、分支与 Prompt。

详见[可插拔任务执行器](coding-runners.md)与完工后的验证闭环[编码闭环设计](../design/coding-loop.md)。
