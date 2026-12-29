# 配置

[English](../configuration.md)

配置放在**数据目录**里，而不是代码检出目录；下文路径均相对数据目录。仓库只提交 `*.example.*` 模板（同时内置在程序里）。下文所有配置都可以手改；域、数据源、微信分流规则、微信隐私策略与 AI 引擎也可以在控制台「设置」里图形化编辑。

## 数据目录

确定顺序（后端、命令行、MCP 与桌面端一致）：`ZENO_ROOT`（或 `--root`；桌面端的 `dataRoot` 设置紧随环境变量之后）→ 已含 `config/domains.json` 的旧版单目录检出（单目录部署继续可用）→ `~/ZenoData`。

只需初始化一次——桌面端首次启动时会自动完成（询问目录，默认 `~/ZenoData`；若 `~/ZenoData` 已有 `config/domains.json` 或 `CLAUDE.local.md` 则直接沿用、不再询问）；命令行方式：

```bash
backend/target/release/zeno-runtime init-root --root ~/ZenoData [--locale en|zh-CN]
```

`init-root` 可重复执行：创建 `config/ state/ inbox/wechat/queue/ todos/ memory/`，仅在缺失时写入起步文件（`CLAUDE.local.md`、`todos/README.md`、记忆模板），并写入托管的 agent 手册。它**不会**生成 `config/domains.json`，也不需要：缺少该文件时 Zeno 以内置的单一默认空间 `personal`（isolation `normal`）运行。只有在「设置 → 数据源」或对话中修改该空间、或新增第二个（隔离）工作区时才会写入该文件。可选文件可从检出目录里的模板起步：

```bash
cp config/sources.example.json  ~/ZenoData/config/sources.json    # 模板里的采集器全部 enabled=false
cp config/events.example.json   ~/ZenoData/config/events.json     # 可选，缺失时使用内置默认
cp config/brain.example.json    ~/ZenoData/config/brain.json      # 可选，AI 引擎（也可在「设置 → AI 引擎」编辑）
cp config/repos.example.json    ~/ZenoData/config/repos.json      # 可选，本地仓库（也可在控制台编辑）
cp inbox/wechat/buckets.example.json ~/ZenoData/inbox/wechat/buckets.json   # 可选，缺失时所有会话归默认工作区
```

由桌面端或后端启动的服务会拿到 `ZENO_ROOT`，并把后端程序目录加入 `PATH`，因此 agent 直接调用 `zeno-sync` / `zeno-status` / `zeno-domains`。在自己的终端里，导出 `ZENO_ROOT` 并把 `backend/target/release` 加入 `PATH` 即可同样使用。

### Agent 手册：托管的 `CLAUDE.md` 与你自己的 `CLAUDE.local.md`

- 数据目录里的 `CLAUDE.md` **由 Zeno 托管**：按 `locale` 从 [`templates/root/zh-CN/CLAUDE.md`](../../templates/root/zh-CN/CLAUDE.md) 或 [`templates/root/en/CLAUDE.md`](../../templates/root/en/CLAUDE.md) 生成；程序内置模板变化时自动重写（旧版本备份到 `state/backups/`）。`AGENTS.md`、`GEMINI.md` 是指向它的托管指引。想接管其中某个文件，删除它的第一行（`zeno:managed` 标记）即可，之后 Zeno 不再改动；没有该标记的文件一律不碰。
- `CLAUDE.local.md` **归你所有**：身份、别名、域实例、路径与账号。Zeno 只在缺失时用 [`CLAUDE.local.example.md`](../../CLAUDE.local.example.md) 生成一次，之后从不改写。
- 仓库自带的 `CLAUDE.md` 是给开发 Zeno 本身的编码 agent 看的，不是运行时手册。

## 域（`config/domains.json`）

每个域一个对象，恰好一个 `is_default: true`（未匹配任何规则的消息归入它）。

- `id` 是待办文件名（`todos/<id>.md`）且参与每条待办的稳定 ID：**一旦投入使用就不要改名**；旧写法、简称一律加到 `aliases`，所有入口（API、MCP、域标签、微信分流规则）都会解析别名。
- `isolation: "strict"` 的域之间严禁串用内容；`work: true` 的域按工作消息分拣。
- `calendar: true`：绑定该域的 AI 运行可只读查询系统日历（`zeno_calendar_events`，macOS）；没有任何域设置时，只有默认域可读。
- `inbox_dir` 是该域的快照目录（`inbox/<名称>`，不能是 `inbox/wechat`）；`short_label` 用于控制台；`brief_tag`（沿用历史字段名）是该域在 agent 域地图里的标签（`[<brief_tag> · P0-P3]`）。
- `reply_style`（可选，最多 300 字，可换行）：对该域回复草稿的要求，例如「对领导正式一点」。不填就按你平时发消息的语气写。控制台入口：工作区设置弹窗里的「回复要求」。

用 `backend/target/release/zeno-domains`（加 `--json` 输出机器可读格式）检查结果。

### 把工作区合并回默认空间

删除工作区（设置 → 数据源与工作区中该工作区的标签、`zeno_configure_domains`）只适用于已无任何引用的工作区：只要待办、分流规则、数据源连接、近期消息，
或下文合并会迁移的任一存储（`repos.json`、笔记、记忆、`events.json`、任务卡等按工作区存放的状态……）仍指向它，删除就会被拒绝，
并列出这些引用、提示改用合并。

不再需要单独隔离的工作区（例如早年的 `family` 域）可以并入默认空间，或用 `--into` 并入另一个 `normal` 空间：

```bash
zeno-domains merge --from family                # 预演：会移动什么、哪些内容会变得可见、注意事项
zeno-domains merge --from family --apply        # 先备份，再合并
```

它的待办按分区追加到目标待办文件，**ID 保持不变**（未完成的自动加 `#<名称>` 标签；可用 `--tag <标签>` 或
`--no-tag`）；记忆并入通用个人记忆（只提到一个其他隔离工作区的行转入该工作区的记忆，提到多个的行移到记忆归档）；数据源连接、快照与同步游标、
微信分流规则、`events.json` / `repos.json` / 笔记 / 角色 / 技能中的引用，以及按域存放的状态（任务卡、草稿、附件、交付物、对话）
随之迁移；它的所有旧写法（ID、名称、别名、收件目录名）都变成目标空间的别名，历史记录照常解析。合并 `strict` 工作区还需加
`--allow-strict`：预演会列出合并后对默认空间可见的内容。该工作区仍有进行中的工作（同步、对话、会话、排队项）时会拒绝；
无法自动解决的冲突（第二个飞书 / 企业微信连接、两边都配了 Obsidian Vault、两边有同名邮箱账号或同 ID 待办）同样拒绝。
所有改动前的文件先复制到 `state/backups/domain-merge-<id>-<时间>/`；中途中断（或因数据在合并期间发生变化而停止）时重新运行同一命令即可续完，也可以用 `zeno-domains merge --from <id> --abandon` 放弃这次合并（不会撤销已完成的部分；需要时先从备份的 `files/` 还原）。飞书连接的
实时事件随连接一起迁移。命令行合并前请先退出 Zeno（或停止其后台服务）；在控制台合并后请重启后台服务。细节见 `docs/design/phase4-merge-api.md`。

## 采集器（`config/sources.json`）

每个采集器都是 `connections` 列表里的一个**连接**，用 `workspace` 绑定到域。模板全部 `enabled: false`；关闭的连接会被跳过，不发任何网络请求。

```json
{
  "version": 2,
  "connections": [
    {"id": "work-github", "kind": "github", "label": "GitHub", "enabled": true, "workspace": "work", "primary": true, "config": {"repos": ["acme/core"]}},
    {"id": "work-github-2", "kind": "github", "label": "开源", "enabled": true, "workspace": "work", "primary": false, "config": {"repos": ["acme/oss"]}}
  ],
  "wechat": {"enabled": false}
}
```

- `workspace` 为域 id 或别名（省略 = 默认域；不存在的会报错）。id 仅限小写字母、数字与 `-`（≤ 48 位），以字母或数字开头和结尾，且不能等于 `all`、`wechat`、`feishu`、`wecom`、`mail`、`slack` 或任一工作区的 id、别名、名称（`zeno-sync --only` 会优先按这些解析）；同样，工作区的写法也不能与已有连接 id 相同。`config` 是采集器设置（见下表），不含 `enabled`。
- 某 `(工作区, 类型)` 的**主连接**同步到 `<inbox>/<kind>`，source key 为 `<inbox_key>_<kind>`，默认凭据 `zeno-<域>-<kind>-token|secret` / `ZENO_<域>_<KIND>_TOKEN|SECRET`。只有 `github`、`gitlab`、`cnb`、`dingtalk`、`slack` 可以有额外连接（`"primary": false`）：同步到 `<inbox>/<kind>/<id>`，source key 为 `<inbox_key>_<kind>_<id>`，默认凭据 `zeno-<域>-<kind>-<id>-token|secret` / `ZENO_<域>_<KIND>_<ID>_TOKEN|SECRET`。飞书、企业微信每个工作区一个连接；邮箱每个工作区一个连接、可含多个 `accounts`。已保存的连接只要还在原工作区，`primary` 就不会变（要换主连接请删除后重建）。额外连接不会回退到本机的 `gh` 登录或 Git 凭据助手，需要单独保存自己的 Token。把连接移到其他工作区时，会把它此前使用的凭据名写进它的配置，已存的 Token 继续可用。
- 把连接改到其他工作区或删除连接时，它原来的快照目录会移到 `state/archived-snapshots/<时间戳>/<source_key>/`，不会留在原工作区里被读到。
- `zeno-sync --only <连接 id>` 只同步这一个连接（多个 id 用逗号隔开，会并行同步）；`--only slack` 同步所有 Slack 连接。
- **旧文件。** 旧格式（`domains.<域 id>.<类型>`）不再被读取。`zeno-server` 启动时会自动转换（每个分区变成主连接 `<域>-<类型>`，快照目录、同步游标与凭据名都不变；原文件备份到 `state/backups/sources-v2-<时间>/`）；也可以手动执行 `zeno-runtime migrate-sources`（预演）与 `zeno-runtime migrate-sources --apply`。见 [MIGRATING.md](../MIGRATING.md)。

| 类型 | 主要配置 |
| --- | --- |
| `feishu` | `lark-cli` profile、回溯时长、采集哪些类型、`watch_chat_ids`、可选的实时事件（`streams`，见下文） |
| `wecom` | 官方 `@wecom/cli`（`wecom-cli` profile / 独立隔离 `WECOM_CLI_CONFIG_DIR`），采集待办、日程、会议、机器人会话与可选审批；可选开启 `stream_enabled` + `bot_id` + Bot Secret（`keychain_service` / `env_var`）通过智能机器人长连接（`wss://openws.work.weixin.qq.com`）实时监听单聊与群 `@` 消息 |
| `gitlab` | `base_url`、Token（`keychain_service` / `env_var`）、`local_repo_roots` |
| `github` | `repos`、Token（`keychain_service` / `env_var`，都没有时主连接回退 `gh auth token`）、可选 `api_base` |
| `cnb` | `repos`（`owner/repo`，直接粘贴仓库网址也行）、Token（`keychain_service` / `env_var`，都没配时主连接回退到 `credential_workdir` 的 git 凭据）；读取 PR / issue 需要令牌带 `repo-pr:r`、`repo-issue:r`、`repo-basic-info:r` |
| `dingtalk` | 企业内部应用：`client_id`、应用密钥（`keychain_service` / `env_var`）、用于读取个人待办的 `union_id` |
| `slack` | User OAuth Token（`keychain_service` / `env_var`）、`watch_channels`、`exclude_channels`、`lookback_hours_initial`（1–168，默认 24），见下文 |
| `mail` | IMAP 或 Exchange EWS 账户；密码走钥匙串 / 环境变量（见 [design/mail-collector.md](../design/mail-collector.md)） |

**飞书实时事件。** 飞书连接的 `config.streams` 列出 `feishu-events` 通过 `lark-cli event consume` 接收的事件，使用该连接的 `profile`，写入该连接所属工作区的收件目录：

```json
"streams": [{"event_key": "im.message.receive_v1", "as": "bot", "enabled": true, "note": "发给机器人的消息"}]
```

`event_key` 在同一连接内不能重复；`as` 为 `bot`、`user` 或 `auto`（默认）；条目与连接都启用时才会接收。`feishu-events` 每隔几秒检查一次配置并自行启停，改动后无需重启；把连接移到其他工作区，事件也随之写入新工作区。事件本身不会启动 AI，由[新消息分拣](background-services.md#新消息分拣)决定。飞书只向机器人推送消息事件，你本人的私聊改为每 2 分钟检查一次。（以前写在 `config/events.json` 的 `feishu_streams`，见 [MIGRATING.md](../MIGRATING.md)。）

**Slack。** 每个连接用你自己的账号读取一个 Slack 工作区，需要先在那里创建一个应用：

1. 在**设置 → 数据源**添加 Slack，点**创建 Slack 应用**。打开的页面已经填好，选择你的 Slack 工作区并确认。
2. 在应用页面点 **Install to Workspace** 并允许访问。有些公司需要先由管理员批准。
3. 打开 **OAuth & Permissions**，复制 **User OAuth Token**（以 `xoxp-` 开头），粘贴到连接里。机器人 Token（`xoxb-`）不能用。

- **会读取：** 私聊和多人私聊、@ 你的消息、你自己发的消息、你参与的话题，以及 `watch_channels` 中频道的全部消息。@ 你或你发言前后的少量消息会作为上下文保存。
- **不读取：** 频道里的其他消息、只有 `@here` / `@channel` 的消息，以及 `exclude_channels` 中的会话（填频道名或对方姓名）。不下载文件内容。
- Zeno 只读取，不会在 Slack 里发消息、加表情或标记已读。细节见 [design/slack-source.md](../design/slack-source.md)。

Token 只放系统凭据库（macOS 钥匙串 / Windows 凭据管理器）或环境变量，配置里只写名字，例如 macOS：

```zsh
read -s "PAT?GitLab PAT: " && security add-generic-password -U -a "$USER" -s "zeno-work-gitlab-token" -w "$PAT" && unset PAT
```

Windows 上 Token 保存在 **Windows 凭据管理器**（控制面板 → 凭据管理器 → Windows 凭据 → 普通凭据），条目名为 `zeno.<service>`（用户名 `zeno`），例如 `zeno.zeno-work-gitlab-token`。建议直接在控制台保存（**设置 → 数据源**中的 Token 输入框会直接写入）；需要查看或删除时在凭据管理器中操作即可。

Linux（无钥匙串）使用配置的 `env_var`。

## 本地仓库（`config/repos.json`）

每个工作区使用的代码仓库与文件夹。只有你或 Zeno 指明仓库时，任务才会用到它；任务里的文字不会自动绑定仓库。登记在 `strict` 工作区的仓库（及其内部任何路径）只属于该工作区。

```json
{
  "version": 1,
  "repos": [
    {"workspace": "work", "name": "svc", "path": "~/code/svc", "keywords": ["计费"], "cnb_repo": "org/svc", "edit_mode": "worktree"}
  ]
}
```

- `path` 为绝对路径或以 `~/` 开头，目录可以暂时不存在。`workspace` 为域 id 或别名（省略 = 默认域；不存在的会报错）。`name` 默认取目录名；`keywords`、`cnb_repo`、`edit_mode`（默认 `worktree`，或 `direct`）可省略。`keywords` 帮 Zeno 区分各个仓库，写项目名、别名这类专有的词，不要写常用词。
- `about` 用一句话说明仓库的用途，Zeno 靠它判断该用哪个仓库。夜间记忆整理会自动写上，并登记你做过事的仓库（通过 Zeno 做过，或与已登记仓库同目录、同远程归属且近 30 天有你自己的提交）。你改过或清空的说明、移除的仓库都不会再被改回来，记录在 `state/repo_learning.json`。`config/memory.json` 的 `dreaming.mode` 不是 `propose` 时不做这件事。
- `verify` 是该仓库的编码闭环策略（见 [coding-loop.md](../coding-loop.md)）。其中含有会在本机执行的命令，因此只能直接编辑文件：控制台只显示是否已配置，每次保存都原样保留，并拒绝修改。
- 文件无法读取时一律报错，不会当作「没有仓库」（否则隔离工作区的仓库归属会丢失）；此时控制台显示错误，并拒绝保存仓库列表。
- 旧的 `config/projects.yaml` 不再被读取，`zeno-server` 启动时会一次性转换。见 [MIGRATING.md](../MIGRATING.md)。

## 微信队列与分流规则（`inbox/wechat/buckets.json`）

微信消息通过你投递到 `inbox/wechat/queue/` 的文件进入（JSON / JSONL / Markdown / TXT，格式见 [`inbox/wechat/README.md`](../../inbox/wechat/README.md)），下次 `zeno-sync`（或桌面端运行时，文件出现几秒后的新消息分拣）时入库；也可以由采集插件（见下）提供。

### 采集插件（`wechat.plugin`）

采集插件是**你自己安装**的程序，负责把新的微信消息交给 Zeno。它只提供消息和同步断点；去重、隐私策略、脱敏与分流都由 Zeno 在写入之前完成。Zeno 本身不附带任何插件。

打开「设置 → 数据源 → 微信 → 采集插件」，把插件包（`.zip`，不用解压）拖进页面。Zeno 会先检查插件包是否完整、是否适用于这台电脑，并显示名称、版本和 SHA-256；在你点「安装」之前不会运行其中的任何内容。按页面提示完成准备步骤，再打开开关并保存。拖入新版本的包就是升级；新版本不能用时会保留旧版本。插件以你的用户权限运行，只安装你信任的人发来的包。保存后的设置在 `config/sources.json`：

```json
"wechat": {
  "enabled": true,
  "plugin": {"enabled": true, "options": {"account": "me"}, "lookback_hours_initial": 24, "max_messages_per_sync": 200}
}
```

| 键 | 含义 |
| --- | --- |
| `enabled` | 默认 `false`；需要先安装插件 |
| `options` | 插件提供的选项的值（在页面中设置）；不要放密钥 |
| `lookback_hours_initial` | 1–720，默认 24；只在还没有同步断点时使用 |
| `max_messages_per_sync` | 1–2000，默认 200，只计实际入库的消息（被屏蔽的会话不占名额）；超出的部分下次同步继续 |

只有设置页面能安装插件，Zeno 的对话工具不能安装或设置它。插件消息的 ID 形如 `wx3:<数字>` 或 `wx4:<数字>`，由插件决定。程序放在 `state/plugins/wechat-app/`，插件自己的数据放在 `state/plugins/wechat/`，「卸载」会删除这两处。插件出错时微信数据源显示为部分失败（`partial`），断点保持不变，队列文件不受影响；如果需要你做一次性设置，会收到提醒，页面上会显示具体步骤。如果插件不提供「@ 了谁」，「仅 @ 我」会话要靠 `config/events.json` 的 `triage_prescreen.self_aliases`（你在群里的称呼）判断；没有填写时这些消息会被跳过，并给出警告。其他能力取决于插件：待办或任务用到消息里的文件和图片时才去取，被屏蔽的会话不取；`zeno_search_wechat` 会搜索插件能读到的全部消息，插件不支持时只搜索已经采集入库的消息，两种情况都按当前隐私策略过滤；如果插件提供了微信写入的文件位置，新消息几秒内就会同步，不用再等两分钟一次（由 Zeno.app 监视这些文件）。编写和打包插件请看 [`docs/design/collector-plugins.md`](../design/collector-plugins.md)。

### 分流规则与隐私策略

分流规则按会话名（关键词，支持 `re:` 正则）或内容把会话归到某个工作区。在控制台和对话里它们就是一串有序规则 `{workspace, chat_keywords, content_keywords, scoped_rules}`；一条都没命中的会话留在默认工作区。磁盘上仍存于 `inbox/wechat/buckets.json`（每条规则是一个有名字的「桶」；名字保持不变，因为队列文件可以显式写 `bucket`、计数也按它统计；`ignore_chats` 也在这里）。匹配顺序：各规则 `chat_keywords` → 各规则可选的 `scoped_rules`（`[{"chat_keywords": [...], "content_keywords": [...]}]`，会话名**且**内容同时命中才归入，适合只把某个私聊里与特定项目相关的消息分到该域）→ 各规则 `content_keywords` → `default_bucket`（默认域的一条规则）。规则按文件顺序尝试，且每次保存都让文件保持工作区顺序：规则按 `domains.json` 中的域顺序稳定排序，同一工作区内保留你的顺序（一个会话同时命中两个工作区的规则时，`domains.json` 中靠前的工作区优先）。保存时若重排了规则，会在提示里说明；未改动的保存从不重排。旧版本写出的、未按工作区顺序排列的文件，只有在不改变任何已知会话归属时才会在服务启动时自动排序；否则服务只记录告警、保持原样，等你检查并保存分流规则。

`config/wechat_policy.json` 中的微信隐私策略（黑名单——不再采集且隐藏已采集的历史消息、只放行 @我、脱敏级别、自动忽略公众号 / 文件传输助手 / 系统提示）有内置默认值，推荐在控制台编辑。

## 控制台「设置」

保存时带版本号检测冲突、写前自动备份到 `state/backups/`、原子写入。

- **数据源**（有多个工作区时名为**数据源与工作区**）：「全部」标签加每个工作区一个标签，集中显示该工作区的数据源、微信分流、Obsidian 库与本地仓库；所有改动进同一份草稿，一次保存（一个请求原子写入 `config/domains.json`、`config/sources.json`、`config/repos.json`、`inbox/wechat/buckets.json` 与微信隐私策略）。
  - 顶部「共享数据源 · 微信」卡片：微信开关；隐私策略；测试工具（输入会话名 / 正文看归属与跨域重叠，最近会话列表可一键「归到某域」「加入黑名单」）；采集插件。
  - 每个工作区：名称 / 颜色 / 别名 / 标签 / 隔离级别 / 默认域、飞书 / GitLab / GitHub / CNB / 邮件采集器，以及属于该域的微信分流规则。
  - 保存前会列出归属将改变的会话。域 `id` 与收件目录建好后只读；仍有待办、采集器或近期消息的域不能删；被引用的别名不能删；切换默认域需二次确认。
- **AI 引擎**：运行模式（本地 CLI / 通用 Webhook / 暂停）、自动探测本机 CLI（Claude Code / Codex / Antigravity / OpenCode 等）、模型、推理深度、权限模式、合并窗口与超时，一键只读连通测试与近期调度日志。
- **运行状态**：后台任务、新消息分拣、兜底预检、日志；桌面端里还有开机自启、托盘等设置。
- **语言**：`zh-CN` 或 `en`，存为 `config/runtime.json` 的 `locale`（留空自动识别：已有中文待办 → `zh-CN`，否则跟随系统，再否则 `en`）。影响控制台、桌面端菜单、通知、飞书卡片，以及新建待办文件的标题。

## 运行参数（`config/runtime.json`）

全部可选：`http_proxy`（手动指定出网代理，仅在可连通时生效；留空或不可达时，在 macOS / Windows 上跟随系统代理，无系统代理或系统代理不可达则直连；环境变量 `HTTPS_PROXY` 优先于以上设置；不支持 PAC 自动代理）、`extra_path`（追加到子进程 PATH 前，如 `lark-cli` 所在目录）、`home_timezone` / `display_timezone`、`locale`、`logo`（控制台里画的 Zeno，底色就是主题色，已配对的手机一起跟随）、`launchd_prefix`（仅 launchd 部署）、`legacy_aliases`（见 [MIGRATING.md](../MIGRATING.md)）、`task_runner`（见 [coding-runners.md](coding-runners.md)）、`chat_secret_paths`。数据目录本身由 `ZENO_ROOT` / 桌面端决定（见[数据目录](#数据目录)）。

## 语音输入

Zeno 找到可用的转写方式时，输入框里会出现麦克风按钮（快捷键 `⌘⇧D`，Windows / Linux 为 `Ctrl+Shift+D`），不需要另外开启：

- **Mac 本机**（macOS 26 及以上）：应用自带 `zeno-speech`，使用系统的语音识别，录音不离开这台 Mac。第一次录音时，macOS 会下载一次语言包。从源码运行时，用 `node desktop/scripts/build-speech-helper.mjs` 编译它（需要 Xcode 26）。
- **Google 的 [Gemini API CLI](https://ai.google.dev/gemini-api/docs/cli)**（`gemini-api`）：本机不行时使用；在较早的 macOS、Windows 与 Linux 上只能用它。请自行安装并设置自己的 API key（`gemini-api auth login`，或环境变量 `GEMINI_API_KEY`）。**这时录音会用你的 key 上传到 Google**；麦克风按钮会写明当前引擎，本该由本机转写的录音改走云端时，每次都会提示。

手机把录音交给电脑，按同样的方式转写。语言跟随控制台的界面语言。

特殊安装可用的环境变量：`ZENO_GEMINI_API_BIN`（CLI 的路径或名称）、`ZENO_SPEECH_BIN`（本机识别程序的路径）。设计说明见 [voice-input.md](../design/voice-input.md)。

## 待办文件

待办文件在第一次写入时按模板自动创建，含四个分区；见 [`todos/README.md`](../../todos/README.md) 与 [CLAUDE.md 中文版](../../templates/root/zh-CN/CLAUDE.md)（写入数据目录） 里的行内 token 约定。

### 标签

在待办任务行里写 `#标签` 即可归类（如 `- [ ] **买菜** #家庭`）；快速新建、`zeno_add_todo`（`tags` 参数）与 agent 都可以写。今日列表把标签显示为卡片上的小胶囊，点一下即可筛选，对待处理 / 已延后 / 已完成都生效；`zeno_get_todos` 返回 `tags`，可用 `tag` 参数筛选。增删标签不会改变待办的稳定 ID。规则：

- `#`（或全角 `＃`）须位于行首，或紧跟空格、左括号、标点之后；不能紧跟字母、数字、汉字，所以 `repo#12`、`C#`、`F#`、`买菜#家庭` 都不是标签。
- 之后是 1–32 个字母、数字、汉字、`_`、`-` 或 `/`，以字母、数字或汉字开头，至少含一个字母或汉字；遇到空格、标点、右括号、`*` 或反引号结束。`#12`、`##`、`# `、`#话题#` 这类双井号写法以及 `&#39;` 这类 HTML 实体都不算。
- URL 与 `代码片段` 内的不算，显式写法 `` `#标签` `` 除外；加粗内也有效（`**买菜 #家庭**`）。子项（来源、链接、`关联：`）不参与解析。
- 不区分大小写，显示首次出现的写法。
