# 配置

[English](../configuration.md)

配置放在**数据目录**里，而不是代码检出目录；下文路径均相对数据目录。仓库只提交 `*.example.*` 模板（同时内置在程序里）。下文所有配置都可以手改；域、数据源、微信分桶、微信隐私策略与 AI 引擎也可以在控制台「设置」里图形化编辑。

## 数据目录

确定顺序（后端、命令行、MCP 与桌面端一致）：`ZENO_ROOT`（或 `--root`；桌面端的 `dataRoot` 设置紧随环境变量之后）→ 已含 `config/domains.json` 的旧版单目录检出（单目录部署继续可用）→ `~/ZenoData`。

只需初始化一次——桌面端首次启动时会自动完成（询问目录，默认 `~/ZenoData`；若 `~/ZenoData` 已有 `config/domains.json` 则直接沿用、不再询问）；命令行方式：

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData [--locale en|zh-CN]
```

`init-root` 可重复执行：创建 `config/ state/ inbox/wechat/queue/ todos/ memory/`，仅在缺失时写入起步文件（`CLAUDE.local.md`、`todos/README.md`、记忆模板），并写入托管的 agent 手册。它**不会**生成 `config/domains.json`：由控制台首次运行欢迎页或「设置 → 域与数据源」生成（此时把 example 当模板显示，保存即生成真实文件）。`zeno-sync`、`zeno-domains`、`zeno-mcp` 在该文件存在前会拒绝运行。可选文件可从检出目录里的模板起步：

```bash
cp config/sources.example.json  ~/ZenoData/config/sources.json    # 模板里的采集器全部 enabled=false
cp config/events.example.json   ~/ZenoData/config/events.json     # 可选，缺失时使用内置默认
cp config/brain.example.json    ~/ZenoData/config/brain.json      # 可选，AI 引擎（也可在「设置 → AI 引擎」编辑）
cp config/projects.example.yaml ~/ZenoData/config/projects.yaml   # 可选
cp inbox/wechat/buckets.example.json ~/ZenoData/inbox/wechat/buckets.json   # 可选，缺失时所有会话归默认桶
```

由桌面端或后端启动的服务会拿到 `ZENO_ROOT`，并把后端程序目录加入 `PATH`，因此 agent 直接调用 `zeno-sync` / `zeno-status` / `zeno-domains`。在自己的终端里，导出 `ZENO_ROOT` 并把 `backend/target/release` 加入 `PATH` 即可同样使用。

### Agent 手册：托管的 `CLAUDE.md` 与你自己的 `CLAUDE.local.md`

- 数据目录里的 `CLAUDE.md` **由 Zeno 托管**：按 `locale` 从 [`templates/root/zh-CN/CLAUDE.md`](../../templates/root/zh-CN/CLAUDE.md) 或 [`templates/root/en/CLAUDE.md`](../../templates/root/en/CLAUDE.md) 生成；程序内置模板变化时自动重写（旧版本备份到 `state/backups/`）。`AGENTS.md`、`GEMINI.md` 是指向它的托管指引。想接管其中某个文件，删除它的第一行（`zeno:managed` 标记）即可，之后 Zeno 不再改动；没有该标记的文件一律不碰。
- `CLAUDE.local.md` **归你所有**：身份、别名、域实例、路径与账号。Zeno 只在缺失时用 [`CLAUDE.local.example.md`](../../CLAUDE.local.example.md) 生成一次，之后从不改写。
- 仓库自带的 `CLAUDE.md` 是给开发 Zeno 本身的编码 agent 看的，不是运行时手册。

## 域（`config/domains.json`）

每个域一个对象，恰好一个 `is_default: true`（未匹配任何规则的消息归入它）。

- `id` 是待办文件名（`todos/<id>.md`）且参与每条待办的稳定 ID：**一旦投入使用就不要改名**；旧写法、简称一律加到 `aliases`，所有入口（API、MCP、域标签、分桶）都会解析别名。
- `isolation: "strict"` 的域之间严禁串用内容；`work: true` 的域参与工作类预筛。
- `calendar: true`：绑定该域的 AI 运行可只读查询系统日历（`zeno_calendar_events`，macOS）；没有任何域设置时，只有默认域可读。
- `inbox_dir` 是该域的快照目录；`short_label` 用于控制台；`brief_tag`（沿用历史字段名）是该域在 agent 域地图里的标签（`[<brief_tag> · P0-P3]`）。

用 `backend/target/release/zeno-domains`（加 `--json` 输出机器可读格式）检查结果。

## 采集器（`config/sources.json`）

在 `domains.<域 id>` 下配置。模板全部 `enabled: false`；关闭的采集器会被跳过，不发任何网络请求。

| 类型 | 主要配置 |
| --- | --- |
| `feishu` | `lark-cli` profile、回溯时长、采集哪些类型、`watch_chat_ids` |
| `wecom` | 官方 `@wecom/cli`（`wecom-cli` profile / 独立隔离 `WECOM_CLI_CONFIG_DIR`），采集待办、日程、会议、机器人会话与可选审批；可选开启 `stream_enabled` + `bot_id` + Bot Secret（`keychain_service` / `env_var`）通过智能机器人长连接（`wss://openws.work.weixin.qq.com`）实时监听单聊与群 `@` 消息 |
| `gitlab` | `base_url`、Token（`keychain_service` / `env_var`）、`local_repo_roots` |
| `github` | `repos`、Token（`keychain_service` / `env_var`，都没有时回退 `gh auth token`）、可选 `api_base` |
| `cnb` | `repos`（`owner/repo`，直接粘贴仓库网址也行）、Token（`keychain_service` / `env_var`，都没配时回退到 `credential_workdir` 的 git 凭据）；读取 PR / issue 需要令牌带 `repo-pr:r`、`repo-issue:r`、`repo-basic-info:r` |
| `dingtalk` | 企业内部应用：`client_id`、应用密钥（`keychain_service` / `env_var`）、用于读取个人待办的 `union_id` |
| `mail` | IMAP 或 Exchange EWS 账户；密码走钥匙串 / 环境变量（见 [design/mail-collector.md](../design/mail-collector.md)） |

Token 只放系统凭据库（macOS 钥匙串 / Windows 凭据管理器）或环境变量，配置里只写名字，例如 macOS：

```zsh
read -s "PAT?GitLab PAT: " && security add-generic-password -U -a "$USER" -s "zeno-work-gitlab-token" -w "$PAT" && unset PAT
```

Windows 上 Token 保存在 **Windows 凭据管理器**（控制面板 → 凭据管理器 → Windows 凭据 → 普通凭据），条目名为 `zeno.<service>`（用户名 `zeno`），例如 `zeno.zeno-work-gitlab-token`。建议直接在控制台保存（**设置 → 域与数据源**中的 Token 输入框会直接写入）；需要查看或删除时在凭据管理器中操作即可。

Linux（无钥匙串）使用配置的 `env_var`。

## 微信队列与分桶（`inbox/wechat/buckets.json`）

微信消息只通过你投递到 `inbox/wechat/queue/` 的文件进入（JSON / JSONL / Markdown / TXT，格式见 [`inbox/wechat/README.md`](../../inbox/wechat/README.md)），下次 `zeno-sync`（或桌面端 Watch）时入库。

分桶规则：会话名关键词（支持 `re:` 正则）→ 桶 → 域。匹配顺序：各桶 `chat_keywords` → 各桶可选的 `scoped_rules`（`[{"chat_keywords": [...], "content_keywords": [...]}]`，会话名**且**内容同时命中才归入该桶，适合只把某个私聊里与特定项目相关的消息分到该域）→ 各桶 `content_keywords` → `default_bucket`（由默认域自动推导）。桶的优先级 = 域在 `domains.json` 中的顺序，域内按桶顺序。

微信隐私策略（黑名单——不再采集且隐藏已采集的历史消息、只放行 @我、脱敏级别、自动忽略公众号 / 文件传输助手 / 系统提示）有内置默认值，推荐在控制台编辑。

## 控制台「设置」

保存时带版本号检测冲突、写前自动备份到 `state/backups/`、原子写入。

- **域与数据源**：所有改动进同一份草稿，一次保存（一个请求原子写入 `config/domains.json`、`config/sources.json`、`inbox/wechat/buckets.json` 与微信隐私策略）。
  - 顶部「共享数据源 · 微信」卡片：微信开关；隐私策略；测试工具（输入会话名 / 正文看归属与跨域重叠，最近会话列表可一键「归到某域」「加入黑名单」）；默认折叠的高级参数。
  - 每个域：名称 / 颜色 / 别名 / 标签 / 隔离级别 / 默认域、飞书 / GitLab / GitHub / CNB / 邮件采集器，以及属于该域的微信分桶。
  - 保存前会列出归属将改变的会话。域 `id` 与收件目录建好后只读；仍有待办、采集器或近期消息的域不能删；被引用的别名不能删；切换默认域需二次确认。
- **AI 引擎**：运行模式（本地 CLI / 通用 Webhook / 暂停）、自动探测本机 CLI（Claude Code / Codex / Antigravity / OpenCode 等）、模型、推理深度、权限模式、合并窗口与超时，一键只读连通测试与近期调度日志。
- **运行状态**：后台任务、预筛兜底、日志；桌面端里还有开机自启、托盘等设置。
- **语言**：`zh-CN` 或 `en`，存为 `config/runtime.json` 的 `locale`（留空自动识别：已有中文待办 → `zh-CN`，否则跟随系统，再否则 `en`）。影响控制台、桌面端菜单、通知、飞书卡片，以及新建待办文件的标题。

## 运行参数（`config/runtime.json`）

全部可选：`http_proxy`（仅在可连通时注入给采集子进程）、`extra_path`（追加到子进程 PATH 前，如 `lark-cli` 所在目录）、`home_timezone` / `display_timezone`、`locale`、`launchd_prefix`（仅 launchd 部署）、`legacy_aliases`（见 [MIGRATING.md](../MIGRATING.md)）、`task_runner`（见 [coding-runners.md](coding-runners.md)）、`chat_secret_paths`。数据目录本身由 `ZENO_ROOT` / 桌面端决定（见[数据目录](#数据目录)）。

## 待办文件

待办文件在第一次写入时按模板自动创建，含四个分区；见 [`todos/README.md`](../../todos/README.md) 与 [CLAUDE.md 中文版](../../templates/root/zh-CN/CLAUDE.md)（写入数据目录） 里的行内 token 约定。
