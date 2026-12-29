# Zeno 远程访问与安卓客户端（Remote Access v1）

> **English summary:** Lets a paired phone drive Zeno on the owner's computer. `zeno-server` gains a third, default-off loopback listener with device pairing, scoped sessions, a default-deny route allowlist and an attention event stream; a private network (Tailscale Serve) supplies HTTPS and reachability, so there is no cloud account and no relay. The first client is a native Android app (Expo / React Native plus a small Kotlin foreground service). Stage 1 is a thin vertical slice that proves background delivery on a real phone before the shared client packages are extracted. The document below is in Chinese.

> 状态：2026-12-23 主人批准开工，待定项已拍板（§10）。阶段 1 的后端与设置页已实现，未合并；防止休眠与安卓端未开始。
> 依据：现有实现 `zeno-server.rs`（控制台端口与 hooks 监听端口）、`hooks.rs`、`bot/mod.rs`、`chat.rs`。
> 本文件不含凭据或个人数据；示例均为占位。

## 1. 目标与范围

在外面用手机完成三件事：**收到“需要我处理”的通知、批准或拒绝任务、和 Zeno 对话**。任务始终在电脑上执行，手机只是客户端。

v1 不做：iOS、网页远程访问、局域网明文直连、SSH、多台电脑、终端与代码差异、远程修改设置。

架构取舍：

| 做法 | v1 | 原因 |
|---|---|---|
| 执行留在电脑，客户端走鉴权接口 | 采用 | 与 Zeno 现有结构一致 |
| 一次性配对、每设备会话、分级权限、单独撤销 | 采用 | 丢手机时能止损 |
| 共享 `contracts` + `client-runtime` | 第二阶段采用 | 先验证最大风险（§7） |
| 全部走 WebSocket RPC | 不采用 | 现有 HTTP 接口够用；实时只需服务端单向推送 |
| 云端账号、中转、FCM | 不采用 | 不自建云服务；FCM 在部分网络和机型上不可用 |

## 2. 总体结构

```text
手机 App ──HTTPS──> Tailscale Serve ──> 127.0.0.1:3723（远程端口，默认关闭）
                                              │ 会话 → 权限 → 白名单
桌面端 / 浏览器 ──> 127.0.0.1:3721（不变）────┴──> 同一套接口实现
```

- 远程端口只绑定 `127.0.0.1`。外部可达性和 TLS 由 Tailscale Serve 提供，鉴权由 Zeno 负责，两者不互相替代。
- **3721 的行为一行不改**：仍无登录、仍只认本机 Host、仍拒绝带转发头的请求。
- 沿用 hooks 监听端口的先例：独立路由、独立并发额度，手机不会挤占控制台。
- 客户端只认一个 HTTPS 地址，不感知线路。以后换成其他隧道不改协议，但公网入口需另做安全评审（后来增加了直连与公网，见第 11、12 节）。

## 3. 配置与存储

`config/remote.json`（随附 `remote.example.json`；真实文件由 `.gitignore` 忽略，`scripts/check-leaks.mjs` 拒绝推送）：

```json
{
  "enabled": false,
  "port": 3723,
  "allowed_hosts": ["my-computer.example.ts.net"]
}
```

- `enabled` 为真但 `allowed_hosts` 为空时拒绝启动该端口。这里比 hooks 严格：hooks 留空表示不限制。
- 只接受域名（可带端口），不接受 IP、通配符和本机名。配置读不出或不合法时按关闭处理，并在状态里显示原因。
- 开关和端口改动即时生效，不需要重启 Zeno，以免打断正在运行的会话。
- 端口与 3721、hooks 端口相同则校验失败。
- 设备记录存 `state/remote/devices.json`（仅本人可读写）：编号、名称、权限、创建时间、最近使用时间、令牌的 SHA-256。**不保存令牌原文**。文件损坏时所有设备都无法通过鉴权，也不会被覆盖。

管理接口只存在于 3721：`GET /api/remote`（状态与设备）、`POST /api/remote/config`、`POST /api/remote/pairing`、`POST /api/remote/pairing/cancel`、`POST /api/remote/devices/revoke`、`GET /api/remote/tailscale`（只读检测）、`POST /api/remote/tailscale/serve`（用户显式点击一键开启转发）、`POST /api/remote/check`（防 SSRF 的端到端 HTTPS 真连通预检）。

## 4. 配对与会话

1. 链路预检通过后，主人在控制台点“添加设备”即自动生成默认全权限（`read`/`operate`/`approve`）的二维码；权限开关折叠收纳在二维码下方，修改后立即作废旧码并重生成，关闭弹窗同样作废。创建接口只存在于 3721。
2. 后端生成 256 位一次性密钥，10 分钟有效，只在内存中保留其哈希，重启即失效。同一时间只有一个有效二维码，重新生成会作废旧的。
3. 二维码内容为 `zeno://pair?u=<HTTPS 地址>#<密钥>`。密钥不进查询参数、不进日志。
4. App 调用 `POST /api/remote/pair` 提交密钥与设备名，换取 256 位设备令牌。密钥先作废再返回令牌，并发重复兑换只有一次成功。
5. 控制台立即显示新设备；主人不认识就撤销。

规则：

- 令牌用 `Authorization: Bearer` 传递，任何情况下不出现在 URL 中。
- 连续 30 天未使用自动失效，需要重新配对。
- 撤销立即生效：新请求马上被拒，正在进行的事件流和对话流约 1 秒内断开。对话断开不影响电脑上继续执行。
- 配对接口全局限速：每分钟 10 次，超出返回 `429`。
- 令牌在手机上由 Android Keystore 加密保存，排除在系统备份之外。
- 拒绝来自公网入口的请求（Tailscale Funnel、Cloudflare 的标记请求头）。这只是防误配置，不能识别所有公网隧道。
- 远程端口拒绝任何带 `Origin` 的请求。v1 没有浏览器客户端，因此没有 Cookie，也就没有 CSRF 面。

## 5. 权限与接口白名单

默认拒绝：方法 + 路径精确匹配不到白名单，一律 `404`。权限不足返回 `403`。**新增接口不会自动对远程开放。**

| 权限 | 开放的接口 |
|---|---|
| `read` | `GET` overview、domains、settings/locale、settings/appearance（控制台的 Zeno 标志，底色即主题色，手机跟随）、proposals、session/events、session/stream、todos/artifacts、todos/attachments、deliverables 下载、message/context、outbox、html_view、chat/sessions、chat/session、chat/main、chat/main/history、chat/active、chat/engines、chat/queue、chat/spawns、chat/child（子话题与派发记录）、chat/permission/pending（等待授权的工具调用与剩余时间）、chat/attachments/<会话>/<编号>（下载附件）、sessions/queue（待办会话或子话题的排队消息）、proposals/<域>/<编号>/design（方案全文）；`POST` chat/attach；`GET` remote/events、remote/me |
| `operate` | todos/add、todos/update、todos/toggle、outbox/update；chat/ask、chat/steer、chat/cancel、chat/queue 系列、chat/attachments/<会话>（上传附件）；chat/dispatch/stop、chat/dispatch/retry、chat/children/seen、chat/children/hide、chat/children/rename；session/stop、sessions/send、sessions/queue/remove、sessions/queue/resume |
| `approve` | chat/permission/decide、proposals/<域>/<编号>/design/approve、design/revise |

明确不开放（测试逐条断言）：`/mcp`、所有设置与密钥写入、数据源与插件安装、日志与设置导出、`files/open`、`files/pick-dir`、`files/raw`、`session/open`、`chat/permission/request`、`chat/dispatch`、`daemons/restart`、设备与配对管理、`/api/hooks/*`。

**`operate` 不是低风险权限。** 在待办里发消息（`sessions/send`）会直接启动会话，主人在对话里说一句，Zeno 就会派活，所以能对话就可能触发执行。界面必须如实说明，不能写成“仅聊天，安全”。真正的只读设备只给 `read`。对话里的工具审批档位只读电脑端配置，远程请求改不了。

附件路径只接受会话编号和存储时生成的文件编号，任何百分号编码都按不存在处理；方案路径里的域和编号同样如此。上传最大 25 MB，远程端口给 120 秒（控制台仍是 60 秒）。

默认配对给全部三项权限。远程请求沿用现有审批流程，不新增绕过路径。

**批准方案必须带内容校验值**：`expected_hash` 填读取方案时得到的 `plan_hash`，缺少返回 `400`，内容已变返回 `409 hash_mismatch`。控制台与手机相同，保证批准的就是看到的那一版。

**远程批准不能夹带修改**：请求里只能有对象编号、校验值和确认标记，提示词、目录、执行器、`owner_text` 等一律返回 `400`。

收到 `resolved` 时，客户端按 `ref_id` 撤下通知，不按类型匹配。

**远程消息不能指定本机文件和目录**：控制台发 sessions/send 时可以附上任意路径的文件、换仓库或目录。手机上只接受文字、待办卡片动作编号（`card_action`，正文与关联仓库由服务端按卡片记录查表决定）、模型选择，以及用 `{session, id}` 引用的对话附件（`inputs`、`extra_inputs`）；带 `path`、`repo`、`workspace_kind`、`use_worktree`、`base_ref`、`branch` 或其他字段一律返回 `400 remote_send_fields`。

**消息只发一次**：手机在 chat/ask、chat/steer、chat/queue、sessions/send、todos/add 上带请求头 `X-Zeno-Send-Id`（8–64 位字母、数字、`_`、`-`，格式不对返回 `400 invalid_send_id`）。断线后用同一编号重试，如果上一次已经交出去，返回 `409 already_sent`，不会再发一遍。

- 消息被拒绝时编号会放开，可以用同一编号重试；`chat/ask` 在流里返回的“未开始”错误（没有 `id:` 行，例如 `session_busy`）、`200` 里的 `ok: false` 也算被拒绝。
- 编号从收到完整请求起就占用。启动会话最长约 2 分钟，期间重试立即返回 `409 already_sent`，不等结果；之后启动仍可能失败，所以客户端收到后要刷新状态，确认会话确实在运行。
- 编号按设备区分，只在内存里保留最近 512 个，重启 Zeno 或重开远程端口后清空。不带这个头则和以前一样。

**断线续接**：chat/attach 可带 `run_id`。会话当前的回复已经不是这一个时，忽略 `after_seq`，从新回复的开头给起。

## 6. 提醒事件流

现有 `bot::push_event` 是合适的汇合点，但它先检查飞书是否启用，而且调用方分布在多个进程。因此：

- 在飞书开关判断**之前**写入本地事件文件 `state/remote/events.json`。未启用远程访问时不写。
- 每条记录含递增 `seq`、类型、域、对象编号、时间。**不写标题、摘要或消息原文**，App 收到后再凭权限拉取详情。
- 多进程写入用现有文件锁分配 `seq`，每次整份原子替换，保留最近 1000 条。提醒很少，不需要追加写。
- 事件类型：`session_finished`、`reminder_due`，以及新增的 `chat_permission`（对话等待工具授权，目前飞书推送没有覆盖）。
- `chat_reply`：手机用 chat/ask 发起的回复已结束（完成或出错），`ref_id` 与 `session_id` 都是会话编号。手机中途断开也会写；主人自己停止的、从排队消息开始的不写。它不会被 `resolved` 撤下。
- 已处理的审批再写一条 `resolved`，手机据此撤下过期通知。
- 任务卡片与任务组的事件随 [zeno-dispatcher.md](zeno-dispatcher.md) 删除；旧记录里的类型由手机忽略。

`GET /api/remote/events?after=<游标>` 用 SSE 返回：

- **游标是 `<批次>-<seq>`，App 原样保存、原样带回**。批次是事件文件创建时的随机值。只用 `seq` 的话，文件被删或重建后序号从头开始，手机会把新提醒当成看过的而漏掉。
- 帧类型：`attention`（一条提醒）、`reset`（附最新游标）。没有游标、批次不符、早于保留窗口或超前时发 `reset`，App 改为全量刷新待处理列表，不能静默漏掉。
- 关闭远程访问会删除事件文件，重新开启后旧游标自然得到 `reset`。
- 所有转发给手机的流（包括对话），25 秒没有内容就发一次心跳 `: ping`；断线后带最后的游标重连并补发。
- App 只在通知成功展示后才保存游标。

## 7. 安卓端

### 7.1 后台接收

- 用 Kotlin 前台服务持有 SSE 连接，不放在 React Native 的 JS 层：App 在后台时，安卓会暂停 JS 计时器。
- 服务类型用 `specialUse`。目标版本为 Android 15 及以上时，`dataSync` 类型每 24 小时最多运行 6 小时，不能用于常驻。
- 引导用户允许通知、忽略电池优化、允许自启动与后台运行。Doze 会暂停网络访问，官方文档没有说前台服务可以豁免，因此**不能只依赖前台服务**。
- 常驻通知显示连接状态和进行中的任务数；断开超过 5 分钟要明确显示“未连接”。
- **App 是唯一依赖的手机通知渠道，不用飞书兜底**（主人 2026-12-23 拍板）。现有飞书机器人功能不改，但本方案的送达与验收都不计入它。
- 因此断线必须看得见：连不上时常驻通知改为“未连接，提醒会延迟”；恢复后先补发漏掉的提醒，已处理的不再弹出。
- 前台服务之外再加一个系统定时唤醒，定期检查连接并补拉事件，减少服务被系统清理后长时间无提醒的情况。唤醒间隔与实际效果在阶段 1 实测。

### 7.2 界面

- 首页底部浮动栏：待我处理（含进行中）、待办两个标签，旁边的对话按钮打开 Zeno。首页不放页面标题，标签已经说明在哪；待办的工作区筛选固定在顶栏。
- 间距按 iOS 的密度：顶栏 46、列表行上下各 9、正文行高 22，只有长文本用 25（`Txt` 的 `prose`）。验收时系统字体按 1.09 倍看，主人的手机约是这个大小。
- 手感按系统习惯：右滑返回并跟随手指，系统返回手势同样跟手；待办右滑完成、左滑推迟；选择类操作用底部面板。动画在界面线程运行，系统开启“移除动画”时直接到位。浮动栏不做毛玻璃：内容滚动时每一帧都要重新模糊背景，把这份开销留给滚动。
- 等待指纹时就开始读取数据，解锁后直接显示；重新打开对话或任务先显示上次的内容再更新。这些内容**只在内存里，不写入磁盘**，解除配对时清空。
- 折叠屏：窄窗口单栏，宽窗口左列表右详情。按窗口宽度而非机型判断，折叠和展开时保留当前页面与未发送的草稿。
- 宽窗口里，“问 Zeno”、任务对话和待办详情的右上角有铺满按钮。对话与待办各记各的选择，存在手机上；对话在宽度变化（含折叠）后停在原来读的那一段。
- 通知正文只显示固定文案，不带内容；锁屏同样如此。
- 通知上不放“批准”按钮，必须打开看过方案再批准。
- 每次批准都要求指纹或锁屏密码。打开 App 默认只在离开满 1 小时后要求；连接页可以改为 1 分钟或从不，更改时要验证。离开的时间存在手机上，应用被系统关闭后重开也按它计算；手机时间往回调则重新要求。

**指纹只防拿到已解锁手机的人，不是服务端安全边界**：v1 后端不校验指纹结果。若以后需要更强保证，改为用 Keystore 中绑定指纹的密钥对每次批准签名。

## 8. 电脑端

- 设置里新增“远程访问”：开关、连接地址、一键配置转发、真连通预检、二维码、设备列表与撤销、最近访问时间；无已配对设备时展示手机端 APK 下载（地址由发布构建写入后端；没有发布地址时只给本地自签构建命令）。
- 桌面端增加“远程访问时防止休眠”，默认仅接通电源时生效。它拦不住合上盖子导致的睡眠，界面要写明。
- Zeno 不代替用户安装或登录 Tailscale；检测只运行 `status --json` 与 `serve status --json`，且仅在用户显式点击一键配置按钮、远程访问已开启且设置有效时才运行固定的 `tailscale serve --bg <port>`（绝不开启 Funnel、不接收外部参数，也不会转发控制台端口）。其中的账号信息不返回、不记录；若因 Tailnet 未启用 Serve/HTTPS 失败，只提取白名单 `https://login.tailscale.com/` 授权路径给前端跳转。仍保留原始终端命令与一键复制。地址与这台电脑当前的 Tailscale 名称不一致、或开启了 Funnel 时，设置页会提示。
- 出码前通过 `POST /api/remote/check` 验证 `https://<allowed_hosts[0]>/api/remote/me` 经真 TLS 证书、Tailscale Serve 转发到达本机远程监听端口并返回 `401 unauthorized` 指纹；接口不接收外部 URL、禁重定向、禁系统代理，防 SSRF。目标域名就是本机 `Self.DNSName` 时，不在本机解析域名，直接连本机的 Tailnet IP（`100.64.0.0/10` / `fd7a:115c:a1e0::/48`，不返回不记日志），证书与转发照常校验：手机自己解析域名，而电脑可能关闭了 Tailscale DNS，代理软件的 fake-ip 模式也会给出假地址。请求最长等 20 秒，因为首次访问要等 Tailscale 签发证书。每次打开设置页检测一次，保存设置、配置转发或点“重新检测”后再测。预检未通过时阻止生成必失败的二维码并给出明确原因与下一步操作。
- 与电脑上的代理软件共存（依据配置与文档判断，未实测）：系统代理模式一般不冲突；TUN 模式需排除 `100.64.0.0/10` 与 `fd7a:115c:a1e0::/48`。电脑端建议关闭 “Use Tailscale DNS settings”，避免影响内网域名解析；不使用出口节点，不接收子网路由。
- 公司电脑或公司网络上安装组网工具前，需先确认 IT 政策允许。
- 每次远程写操作在 `state/remote/audit.jsonl` 记录设备编号、接口、结果与时间，不记录请求正文。

## 9. 实施与验收

### 阶段 1：最小闭环，先验证最大风险

后端：远程端口、配对、会话、白名单、事件流。安卓：配对、待处理列表、任务详情、批准与拒绝、前台服务通知。界面从简。

**继续投入的条件**：在目标手机上正常使用 3 天，跨 Wi-Fi 与移动网络，包含整夜锁屏。

- 测试事件至少 30 个，90% 在 1 分钟内送达。
- 恢复网络后全部补齐，没有永久丢失，也没有重复批准。
- 后台耗电可以接受。

达不到就停在阶段 1，不继续投入完整 App。先查明是系统清理、休眠断网还是线路问题，再决定调整保活方式或评估厂商推送，由主人拍板。不改用飞书。后端成果保留。

**进度（2026-12-24）**：App 已完成（`mobile/`），在安卓 16 模拟器上用正式包验证通过：扫码配对、批准与拒绝、整组批准、对话授权、撤销后重新配对；界面沿用控制台的配色，主题色跟随控制台，深浅色跟随手机；断网、飞行模式、Doze、进程被杀和重启后的补收，无漏收、无重复启动。日志与文件中没有明文令牌和配对密钥。模拟器不能代替目标手机：上面的 3 天实测和真实的 Tailscale Serve 尚未开始。重启后首次解锁前收不到提醒，因为令牌所在的存储此时仍被系统锁定。

### 阶段 2：共享层

从 Rust 类型生成 `contracts`，抽出不含界面的 `client-runtime`，先让现有网页切换过去并确认无退步，再让 App 使用。

### 阶段 3：完整 App

对话（含断线续接、附件、工具授权）、任务会话跟进、待办、折叠屏双栏。

**进度（2026-12-24）**：文字对话已完成，在模拟器上用假引擎验证过：逐字回复、步骤、中途补充、排队、停止、选项、任务卡与工具授权、话题、断网续接与重发不重复、后台“Zeno 回复了”提醒。同日补齐并在模拟器上验证：发送与查看附件、主对话的归档历史、任务会话（实时进度、追问、排队、停止、方案确认、交付文件）、待办（列表、添加、完成与撤销、改期、稍后、交给 Zeno）、折叠屏双栏与深色。真机、真实模型和真实的 Tailscale Serve 仍未测。

- 停在最新处时跟着回复走；主人往上翻以后，画面不再移动，直到点“回到最新”。
- 发送后没有收到回应就用同一编号重试；约 20 秒仍不通时，文字放回输入框，不丢失。
- 正在看的对话或任务有了结果，不再弹通知。
- 任务进度每 2 秒读取一次，只在画面可见时进行；结束后放慢到 15 秒。
- 每个工作区的待办写入依次进行；电脑上已改过时，用返回的新版本重试一次，内容变了就提示主人。
- 空闲 3 秒以上的连接不再复用：对方可能已经关闭，写请求会直接失败。
- 附件路径、手机相机与相册都不需要新增权限；用其他 App 打开文件时，只给那一份副本的读取权限。
- 回复中发送的消息先尝试插入当前回复，引擎不支持或正在等授权时改为排队，不会打断当前回复。

### 阶段 4：按需扩展

iOS、桌面端连接多台 Zeno、其他线路。

### 后端必测项

- 未启用时端口不监听；3721 的现有鉴权测试全部原样通过。
- Host 不在名单、带 `Origin`、无令牌、错误令牌、过期令牌、已撤销令牌均被拒绝。
- 配对密钥过期、重复使用、并发兑换、限速。
- 遍历全部已知路由：不在白名单的必须返回 `404`；三种权限各自的允许与拒绝。
- 撤销设备后，已打开的事件流和对话流被断开。
- 并发写事件时 `seq` 不重复；裁剪、重建、超前的游标都返回 `reset`。
- 远程批准不带内容校验值返回 `400`。
- 响应、日志与事件文件中不出现令牌、配对密钥和消息原文。
- 桌面端与手机同时批准同一任务，只启动一次。

同步更新 `SECURITY.md`（威胁模型与“不要暴露到网络”一条）、`docs/feature-map.md`、`CHANGELOG.md` 和中英文用户文档。

## 10. 拍板记录（2026-12-23）

1. **不用飞书兜底。** 线路按 Tailscale 设计。手机开代理类 App 时 Tailscale 会断开，期间收不到提醒，恢复后按游标补齐；接受这段延迟。以后若不能接受，再评估云服务器加密转发或 Cloudflare Tunnel，两者都是公网入口，需先补安全评审。
2. **只考虑主人自己安装 APK。** 不上架、不分发，不做应用内更新、多用户和开发者身份验证。
3. **以下留到阶段 1 实测**：`specialUse` 能否开机自启、目标手机系统的后台清理行为、定时唤醒的效果、Tailscale Serve 对长时间 SSE 的缓冲与超时表现。

## 11. 第二层：同一 Wi-Fi 直连

手机和电脑在同一个局域网时不经过 Tailscale，手机开着代理 VPN 也能连；同时配置了 Tailscale 时，离开后自动改走 Tailscale。默认关闭。

```text
同一 Wi-Fi 的手机 ──TLS──> 0.0.0.0:3724 ──┐
外出的手机 ──> Tailscale Serve ──> 127.0.0.1:3723 ──┼──> 相同的鉴权、白名单、幂等、审计
```

- **身份就是密钥**：`state/remote/lan-key.pem`（P-256，`0600`）是唯一保存的东西，手机只核对它的公钥 SHA-256（在二维码里）。证书每次启动时现做，里面的名称、地址和日期都不作数，所以换 IP 不用重签，也不会过期。密钥文件损坏时报错，不自动更换，否则所有手机会无故失联；只有「重置证书」（`POST /api/remote/lan/rotate-key`，仅控制台端口）会换。
- **谁能连**：来源是内网 IPv4（不含 `100.64/10`）；`Host` 等于手机实际连到的 IP 和端口；带任何转发头或 `Origin` 的一律拒绝。最多 64 个连接，握手限 5 秒，空闲连接 2 分钟后断开；同一来源一分钟内 30 次握手失败或 401 就不再理会。被占满只影响直连，不影响 3723。
- **配置**：`config/remote.json` 的 `lan: {enabled, port, host}`。`host` 只决定二维码里写哪个地址。两个监听由同一个监督循环管理，共用一份幂等记录，所以换一条路重发的消息仍算重复。
- **二维码**：`zeno://pair?u=<远程地址>&l=<直连地址>&p=<公钥指纹>&lh=<名称.local>#<密钥>`，`u` 与 `l`+`p` 至少有一个；只有 `u` 时与以前相同。
- **手机怎么选路**：电脑在当前 Wi-Fi 里应答过才优先直连，否则在别的 Wi-Fi 里每次都要先等一个不存在的地址。连上远程、换 Wi-Fi、打开 App 时在后台找一次（至少间隔 30 秒）：先试上次的地址，再试电脑经远程报告的地址（`GET /api/remote/me` 的 `lan`），最后按 `.local` 名称找。
- **绝不重发**：只有一个字节都没发出去的请求才会换另一条路，否则一次批准可能执行两次。
- **不做连接自检**：电脑连自己的局域网地址不经过防火墙，通过了也不能说明手机能连，所以只看监听是否就绪、有没有可用地址，并提示检查防火墙。

## 12. 第三层：公网访问

手机不能用 Tailscale 时（例如代理类 App 占着 VPN），经主人自己的域名连接。默认关闭。

```text
手机 ──TLS──> Cloudflare 或自建反向代理 ──> 127.0.0.1:3725 ──> 与另外两个入口相同的鉴权、白名单、幂等、审计
```

- **单独一个端口**：3723 仍然拒绝公网请求，Tailscale 用户误开 Funnel 时不会因此放行。三个入口由同一个监督循环管理，走同一条处理路径，差别只在 `remote_entry.rs`：认哪个 `Host`、哪些请求头必须有或不能有、从哪里取访客地址。每个入口有自己的并发上限，公网被占满不影响另外两个。
- **配置**：`config/remote.json` 的 `tunnel: {enabled, provider, port, host}`。只有一个域名；不接受 IP、`.local` 和 `.ts.net`。`provider` 决定信哪个请求头：`cloudflare` 看 `CF-Connecting-IP`，`self_hosted_proxy` 看 `X-Real-IP`。缺少、重复或不是地址都返回 `403 forbidden_tunnel`。不看 `X-Forwarded-For`，它的开头由访客自己写。
- **挡住乱试的人，不挡主人**：同一地址（IPv6 按 `/64` 算）一分钟内 30 次 `401` 后返回 `429`。没有全局上限，也不会因为别人输错而作废二维码，否则任何人都能让主人配不了对；密钥有 256 位，猜不到。
- **二维码**：多一个 `t=<公网地址>`，排在 `u` 之后、`l` 之前。含公网地址时 5 分钟失效，因为看到它的人在任何地方都能用。
- **出码前检测**：`POST /api/remote/check {"channel": "tunnel"}` 按域名正常解析并连接，目标只能是已保存的域名，必须有有效证书，不跟随跳转。电脑上的代理返回假地址时也照常连得通，所以不检查解析结果。
- **手机怎么选路**：直连的规则不变；Tailscale 与公网之间，上次应答的那条优先，事件流连不上时马上换另一条。仍然只有一个字节都没发出去的请求才会换路。
- **主人要知道的风险**：域名会出现在公开的证书记录里，会被扫描；TLS 在 Cloudflare 或反向代理处解开一次，对方能看到内容和令牌。所以开启前要确认一次。

## 参考

- [Android 前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types) · [运行时限](https://developer.android.com/develop/background-work/services/fgs/timeout) · [Doze](https://developer.android.com/training/monitoring-device-state/doze-standby) · [开发者验证](https://developer.android.com/developer-verification)
- [Tailscale Serve](https://tailscale.com/docs/features/tailscale-serve)
- T3 Code：[环境鉴权](https://github.com/pingdotgg/t3code/blob/main/docs/internals/04_environment-auth.md) · [远程架构](https://github.com/pingdotgg/t3code/blob/main/docs/internals/05_remote.md) · [连接运行时](https://github.com/pingdotgg/t3code/blob/main/docs/internals/09_connection-runtime.md)
