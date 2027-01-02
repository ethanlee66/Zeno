//! zh-CN / en catalog for user-visible backend text (API errors, desktop notifications, Feishu cards) and the
//! fixed vocabulary of generated todo Markdown. The effective locale per data root comes from
//! [`crate::base::locale::locale`]. LLM prompts live in [`crate::base::prompts`]; model-written content is never translated.
//!
//! Markdown is written in the root's locale but every parser accepts all spellings (see the alias helpers at
//! the end), so years of existing zh-CN todos and files written after a locale switch keep working.
use std::path::Path;

pub use crate::base::locale::Locale;

/// (key, zh-CN, en). An empty `en` falls back to zh-CN; keys double as stable machine codes where noted.
const CATALOG: &[(&str, &str, &str)] = &[
    // HTTP errors (`code` = key without the `err.` prefix).
    ("err.invalid_domain", "domain 必须为 {choices} 之一", "domain must be one of {choices}"),
    ("err.card_not_found", "这条待办没有卡片，请刷新后重试", "This to-do has no card; refresh and try again"),
    ("err.card_action_not_found", "卡片上没有这个动作，请刷新后重试", "The card has no such action; refresh and try again"),
    ("err.card_action_used", "这个动作已经发出过了", "This action was already sent"),
    ("err.missing_id", "id 必填", "id is required"),
    ("err.invalid_session_id", "session_id 格式无效", "Invalid session_id"),
    ("err.children_unfinished", "还有 {n} 条子话题没结束，先等它们做完，或停掉再删除", "{n} child threads have not ended; let them finish or stop them before you delete this"),
    ("err.invalid_logo", "Zeno 的样子无法识别", "This logo cannot be read"),
    ("err.invalid_locale", "locale 无效：{value}（可选 zh-CN / en）", "Invalid locale: {value} (expected zh-CN or en)"),
    ("err.runtime_object", "运行时配置必须为 JSON 对象", "Runtime settings must be a JSON object"),
    ("err.runtime_config_malformed", "config/runtime.json 不是有效的 JSON 对象，已拒绝覆盖（{error}）", "config/runtime.json is not a valid JSON object; refusing to overwrite ({error})"),
    ("err.invalid_http_proxy", "代理地址无效：{value}（示例 http://127.0.0.1:8080）", "Invalid proxy URL: {value} (e.g. http://127.0.0.1:8080)"),
    ("err.invalid_timezone", "时区格式无效：{value}（支持 IANA 名称如 Asia/Shanghai 或偏移量如 +08:00）", "Invalid timezone: {value} (use an IANA name like Asia/Shanghai or an offset like +08:00)"),
    ("err.invalid_extra_path", "extra_path 格式无效，需为路径字符串数组（最多 32 项）", "Invalid extra_path: expected an array of up to 32 path strings"),
    ("err.reminder_min_level", "提醒门槛无效：{value}（可选 all / high / overdue）", "Invalid reminder threshold: {value} (expected all, high, or overdue)"),
    ("err.reminder_quiet_time", "免打扰时间格式无效：{value}（请使用 HH:MM，如 22:00）", "Invalid quiet hours time: {value} (use HH:MM, e.g. 22:00)"),
    ("err.attachment_too_large", "文件超过 20MB 上限", "File exceeds the 20 MB limit"),
    ("err.chat_busy", "同时进行的对话过多，请稍后再试", "Too many concurrent conversations, please try again shortly"),
    ("err.changes_repo_not_found", "找不到这个仓库的改动，请刷新后再试", "The changes of this repository were not found; refresh and try again"),
    ("err.changes_range", "对比的提交无效，请刷新后再试", "The compared commits are not valid; refresh and try again"),
    ("err.changes_file_not_found", "这个文件不在改动列表里，请刷新后再试", "This file is not in the list of changes; refresh and try again"),
    ("err.changes_not_text", "这个文件不展开差异", "The changes of this file are not shown"),
    ("err.changes_git_failed", "读取 git 改动失败，请稍后再试", "Reading the changes from git failed; try again shortly"),
    ("err.changes_app_unknown", "没有找到这个应用", "This app was not found"),
    ("err.changes_open_failed", "用 {app} 打开失败", "Opening with {app} failed"),
    ("err.run_active", "上一条回复还没结束，请先停止或等它完成再修改", "The previous reply is still running; stop it or wait for it before editing"),
    ("err.rewind_conflict", "这条消息已经变化，请刷新后再修改", "This message has changed; refresh and try again"),
    ("err.rewind_unsupported", "这条消息不能修改", "This message cannot be edited"),
    ("err.needs_owner", "当前回复正在等你处理，请先处理再发送", "The current reply is waiting for you; answer it first"),
    ("err.no_active_run", "当前没有进行中的回复", "No reply is currently in progress"),
    ("err.bot_config_object", "bot 配置必须为 JSON 对象", "Bot config must be a JSON object"),
    ("err.bot_provider_unsupported", "当前仅支持 feishu provider", "Only the feishu provider is supported"),
    ("err.bot_profile_required", "启用飞书私人助理时必须填写 lark-cli profile", "A lark-cli profile is required to enable the Feishu assistant"),
    ("err.bot_owner_required", "启用飞书私人助理时必须填写有效的主人 open_id（以 ou_ 开头）", "A valid owner open_id (starting with ou_) is required to enable the Feishu assistant"),
    ("err.bot_unknown_default_domain", "未知默认域：{domain}", "Unknown default domain: {domain}"),
    ("err.bot_not_configured", "请先保存有效的飞书 profile 与主人 open_id (ou_...)", "Save a valid Feishu profile and owner open_id (ou_...) first"),
    ("err.bot_test_failed", "测试卡片发送失败：{error}", "Failed to send the test card: {error}"),
    ("bot.test_sent", "已发送飞书测试卡片，请在飞书私聊中查收。", "Test card sent — check your Feishu direct messages."),
    ("err.remote_config_object", "远程访问配置需为 JSON 对象：enabled 为布尔值，port 为整数，allowed_hosts 为字符串数组", "Remote access settings must be a JSON object: enabled is a boolean, port an integer, allowed_hosts an array of strings"),
    ("err.remote_config_malformed", "config/remote.json 无法读取，远程访问已停用（{error}）", "config/remote.json cannot be read, so remote access is off ({error})"),
    ("err.remote_hosts_required", "启用远程访问前必须填写至少一个允许的主机名", "At least one allowed host name is required to enable remote access"),
    ("err.remote_host_invalid", "主机名无效：{value}（示例 my-computer.example.ts.net；不支持协议头、路径、通配符、本机名或 IP 地址）", "Invalid host name: {value} (e.g. my-computer.example.ts.net; no scheme, path, wildcard, loopback name or IP address)"),
    ("err.remote_port_invalid", "远程访问端口无效：{value}（须在 1024 到 65535 之间）", "Invalid remote access port: {value} (must be between 1024 and 65535)"),
    ("err.remote_port_conflict", "端口 {value} 已用于控制台或 hooks 监听，请换一个", "Port {value} is already used by the console or the hooks listener; pick another one"),
    ("err.remote_lan_host_invalid", "局域网地址无效：{value}（需为 192.168.1.23 这样的内网地址，留空则自动选择）", "Invalid LAN address: {value} (use a private one such as 192.168.1.23, or leave it empty to choose automatically)"),
    ("err.remote_lan_port_invalid", "局域网端口无效：{value}（须在 1024 到 65535 之间）", "Invalid LAN port: {value} (must be between 1024 and 65535)"),
    ("err.remote_lan_port_conflict", "端口 {value} 已被 Zeno 的其他监听使用，请换一个", "Port {value} is already used by another Zeno listener; pick another one"),
    ("err.remote_lan_no_address", "没有可用的局域网地址，请确认电脑已连接 Wi-Fi 或网线，或改用自动选择", "No LAN address available; connect this computer to Wi-Fi or Ethernet, or choose the address automatically"),
    ("err.remote_lan_key_failed", "局域网证书无法使用，请重置证书", "The LAN certificate cannot be used; reset it"),
    ("err.remote_tunnel_host_required", "启用公网访问前必须填写域名", "A domain name is required to enable public access"),
    ("err.remote_tunnel_host_invalid", "公网域名无效：{value}（示例 zeno.example.com；不支持 IP、.local 和 Tailscale 地址）", "Invalid public domain: {value} (e.g. zeno.example.com; no IP, .local or Tailscale address)"),
    ("err.remote_tunnel_port_invalid", "公网访问端口无效：{value}（须在 1024 到 65535 之间）", "Invalid public access port: {value} (must be between 1024 and 65535)"),
    ("err.remote_tunnel_port_conflict", "端口 {value} 已被 Zeno 的其他监听使用，请换一个", "Port {value} is already used by another Zeno listener; pick another one"),
    ("err.remote_disabled", "请先开启一种手机连接方式", "Turn on one of the ways for phones to connect first"),
    ("err.remote_scope_invalid", "权限无效：{value}（可选 read / operate / approve）", "Invalid scope: {value} (expected read, operate or approve)"),
    ("err.remote_device_not_found", "设备不存在或已撤销", "Device not found or already revoked"),
    ("err.remote_devices_unreadable", "设备记录 state/remote/devices.json 无法读取或写入，未做任何改动", "The device records in state/remote/devices.json cannot be read or written; nothing was changed"),
    ("err.tailscale_not_installed", "本机未安装 Tailscale，请先安装并登录", "Tailscale is not installed on this computer; install and sign in first"),
    ("err.tailscale_needs_login", "请先打开 Tailscale 并完成登录", "Open Tailscale and sign in first"),
    ("err.tailscale_stopped", "Tailscale 当前未连接，请先打开并连接", "Tailscale is not connected; open and connect it first"),
    ("err.tailscale_serve_disabled", "Tailscale 后台尚未开启 Serve / HTTPS 证书，请先在 Tailscale 后台启用后重试", "Tailscale Serve / HTTPS certificates are not enabled on your tailnet; enable them in the Tailscale admin console and try again"),
    ("err.tailscale_permission_denied", "当前账号没有执行 tailscale serve 的权限，请在终端手动运行命令或配置 Tailscale operator 权限", "Permission denied running tailscale serve; run the command in a terminal or grant Tailscale operator access"),
    ("err.tailscale_timeout", "配置 Tailscale 转发超时，请检查 Tailscale 状态后重试或手动在终端执行命令", "Configuring Tailscale Serve timed out; check Tailscale or run the command in a terminal"),
    ("err.tailscale_serve_failed", "配置 Tailscale 转发失败，请检查 Tailscale 状态或在终端手动运行命令", "Failed to configure Tailscale Serve; check Tailscale or run the command in a terminal"),
    ("err.remote_check_remote_disabled", "请先保存连接地址并开启远程访问", "Save the address and turn on remote access first"),
    ("err.remote_check_listener_not_ready", "本机远程监听端口尚未就绪，请稍候或检查端口是否被占用", "The local remote listener is not ready yet; wait a moment or check the port"),
    ("err.remote_check_dns_failed", "无法解析该连接地址，请核对域名拼写并确认 Tailscale 已连接", "Couldn't resolve this address; check the host name and make sure Tailscale is connected"),
    ("err.remote_check_tls_error", "HTTPS 证书校验失败，请确认 Tailscale 后台已开启 HTTPS 证书且未被本机代理拦截", "HTTPS certificate check failed; make sure HTTPS certificates are enabled in Tailscale and not intercepted by a local proxy"),
    ("err.remote_check_serve_not_ready", "HTTPS 转发没有回应，请确认 Tailscale Serve 指向当前端口后重新检测", "HTTPS forwarding did not answer; make sure Tailscale Serve targets this port, then check again"),
    ("err.remote_check_host_mismatch", "电脑拒绝了该 Host，请确认连接地址与 Tailscale 设备域名一致", "This computer rejected the Host header; make sure the address matches your Tailscale DNS name"),
    ("err.remote_check_funnel_rejected", "检测到通过公网入口（Funnel / Cloudflare）访问，Zeno 已拒绝，请关闭 Tailscale Funnel", "Traffic arrived through a public entry point (Funnel / Cloudflare) and was rejected; turn off Tailscale Funnel"),
    ("err.remote_check_proxy_interference", "到本机 Tailscale 地址的连接被中断，可能是代理软件的 TUN 模式拦截了 100.64.0.0/10，请将该网段加入代理的排除列表", "The connection to this computer's Tailscale address was cut; a proxy in TUN mode may intercept 100.64.0.0/10, so exclude that range from it"),
    ("err.remote_check_tunnel_dns_failed", "找不到这个域名，请核对拼写；刚添加的域名要等几分钟才生效", "This domain was not found; check the spelling. A new one takes a few minutes to work"),
    ("err.remote_check_tunnel_tls_error", "HTTPS 证书校验失败，请检查域名的证书设置", "HTTPS certificate check failed; check the certificate of this domain"),
    ("err.remote_check_tunnel_not_ready", "域名没有连到这台电脑，请确认 cloudflared 或转发程序正在运行，并且指向上面的本机地址", "The domain does not lead to this computer; make sure cloudflared or your forwarding runs and targets the local address above"),
    ("err.remote_check_tunnel_host_mismatch", "电脑收到的域名与填写的不同，请让转发保留原来的 Host", "This computer was asked for another domain; make sure your forwarding keeps the original Host"),
    ("err.remote_check_tunnel_provider", "转发没有带上访客地址，请核对接入方式；自建反代需设置 X-Real-IP", "The forwarding did not pass on the caller's address; check the connection type. Your own proxy has to set X-Real-IP"),
    ("err.remote_check_edge_blocked", "请求在到达电脑前被拦下，请检查 Cloudflare Access、防火墙或人机验证规则", "The request was stopped before it reached this computer; check Cloudflare Access, firewall or challenge rules"),
    ("err.remote_check_tunnel_unexpected_response", "这个域名没有指向 Zeno，请检查转发目标", "This domain does not lead to Zeno; check the forwarding target"),
    ("err.remote_check_timeout", "检测超时。刚开启转发时 HTTPS 证书可能还在签发，请稍后重新检测；一直超时请检查防火墙，以及代理的 TUN 模式是否排除了 100.64.0.0/10", "The check timed out. Right after forwarding is set up the HTTPS certificate may still be on its way, so check again in a moment; if it keeps timing out, look at your firewall and at whether a proxy in TUN mode excludes 100.64.0.0/10"),
    ("err.remote_check_unexpected_response", "该地址未指向 Zeno 远程端口（或发生了重定向），请检查 Tailscale Serve 转发目标", "This address did not reach the Zeno remote listener (or redirected); check your Tailscale Serve target"),
    ("err.pairing_invalid", "配对码无效或已过期，请在电脑上重新生成", "The pairing code is invalid or expired; create a new one on the computer"),
    ("err.pairing_failed", "配对失败，请查看电脑上的 Zeno 日志", "Pairing failed; see the Zeno logs on the computer"),
    ("err.rate_limited", "尝试过于频繁，请一分钟后再试", "Too many attempts; try again in a minute"),
    ("err.unauthorized", "设备未授权，请重新配对", "This device is not authorized; pair it again"),
    ("err.scope_required", "该设备没有执行此操作的权限", "This device does not have permission for this action"),
    ("err.invalid_send_id", "X-Zeno-Send-Id 无效（8–64 位字母、数字、_ 或 -）", "Invalid X-Zeno-Send-Id (8–64 letters, digits, _ or -)"),
    ("err.already_sent", "这条消息已经发出", "This message was already sent"),
    ("err.remote_approval_edits", "手机上只能批准看到的内容；要修改任务，请在电脑上操作", "A phone can only approve the task as shown; edit it on the computer"),
    ("err.remote_send_fields", "手机上发消息不能指定本机文件、仓库或工作目录；请在电脑上操作", "A message from a phone cannot name files, repositories or folders on the computer; do that on the computer"),
    ("err.expected_hash_required", "缺少任务内容校验值，请刷新后重新确认", "The content hash of the task is missing; refresh and confirm again"),
    ("err.rhythm_kind", "kind 必须为 reminders 或 housekeeping", "kind must be reminders or housekeeping"),
    ("err.schedules_object", "schedules 必须是 JSON 对象", "schedules must be a JSON object"),
    ("err.reminder_interval", "reminders.interval_minutes 必须在 1 到 10 之间", "reminders.interval_minutes must be between 1 and 10"),
    ("err.events_config_malformed", "config/events.json 不是有效的 JSON 对象，已拒绝覆盖，请先手动修复（{error}）", "config/events.json is not a valid JSON object; refusing to overwrite it — fix the file by hand first ({error})"),
    ("err.coding_loop_conflict", "编码闭环配置已在别处修改，请重新加载后再保存", "The coding loop config was changed elsewhere; reload it and save again"),
    ("err.coding_loop_patch", "patch 必须是 JSON 对象", "patch must be a JSON object"),
    ("err.coding_loop_unknown_key", "不支持修改的字段：{key}", "Unsupported field: {key}"),
    ("err.coding_loop_type", "{key} 类型无效（应为 {expected}）", "{key} has the wrong type (expected {expected})"),
    ("err.coding_loop_range", "{key} 必须在 {min} 到 {max} 之间", "{key} must be between {min} and {max}"),
    ("err.coding_loop_model_unknown", "{key}：当前任务执行器没有可用的模型 {provider} / {model}，请在执行器中启用后再选择", "{key}: the active runner does not list the model {provider} / {model}; enable it in the runner first"),
    ("err.runner_stop_failed", "{label} 没有停下来，任务可能还在运行。请到 {label} 里停止。", "{label} did not stop, and the task may still be running. Stop it in {label}."),
    ("err.coding_loop_unknown_runner", "未注册的任务执行器：{runner}", "Unknown task runner: {runner}"),
    ("err.coding_loop_runner_unavailable", "任务执行器 {runner} 当前不可用，无法校验所选模型；请先让该执行器可用，或只选择「执行器默认」", "The task runner {runner} is not available, so the selected model cannot be checked; make the runner available first or pick the runner default"),

    // Desktop notifications.
    ("notify.reminder.title", "Zeno 提醒", "Zeno reminder"),
    ("notify.reminder.soon_15m", "即将开始（15分钟）", "Starting soon (15 min)"),
    ("notify.reminder.soon_60m", "提前 1 小时提醒", "Starting in 1 hour"),
    ("notify.reminder.overdue", "已逾期", "Overdue"),
    ("notify.reminder.today_pm", "今日截止（晚间复核）", "Due today (evening check)"),
    ("notify.reminder.today_am", "今日截止", "Due today"),
    ("reminder.when.soon_15m", "{time} · 15 分钟内", "{time} · within 15 min"),
    ("reminder.when.soon_60m", "{time} · 1 小时内", "{time} · within 1 hour"),
    ("reminder.when.overdue", "{time} · 已逾期", "{time} · overdue"),
    ("reminder.when.today_am", "今日截止", "Due today"),
    ("reminder.when.today_pm", "今日截止（晚间复核）", "Due today (evening check)"),
    ("notify.session_design_ready.title", "Zeno · 任务会话方案待审", "Zeno · Task session design ready for review"),
    ("notify.session_finished.title", "Zeno · 任务会话已结束", "Zeno · Task session finished"),
    ("session.dir_label", "会话目录", "Session folder"),
    ("delivery.title", "任务交付：{title}", "Task delivery: {title}"),
    ("delivery.missing", "> 未按约定交付：会话没有写 `DELIVERY.md`。\n", "> Not delivered as agreed: the session did not write `DELIVERY.md`.\n"),
    ("delivery.last_message", "\n### 会话最后一条回复\n\n{text}\n", "\n### The session's last reply\n\n{text}\n"),
    ("delivery.files", "\n\n### 交付物清单\n\n", "\n\n### Deliverables\n\n"),
    ("delivery.no_files", "（`deliverables/` 中没有文件）\n", "(no files in `deliverables/`)\n"),
    ("delivery.not_stored", "超出上限，仅登记未归档", "over the limit: listed, not archived"),
    ("delivery.secret", " · ⚠️ 疑似含敏感信息", " · ⚠️ may contain secrets"),
    ("delivery.overflow", "\n> {n} 个文件超出数量或大小上限，只登记未归档，请在会话目录中查看。\n", "\n> {n} file(s) exceeded the count or size limit and were only listed; see the session folder.\n"),
    // Domain inference in the all view (domain_pick.rs).
    ("domain_pick.todo", "关联待办 {todo} 属于「{label}」", "Linked todo {todo} belongs to \"{label}\""),
    ("domain_pick.repo", "目标仓库 {repo} 登记在「{label}」", "Target repository {repo} is registered under \"{label}\""),
    ("domain_pick.terms", "内容提到「{label}」的标识：{terms}", "The text mentions markers of \"{label}\": {terms}"),
    ("domain_pick.default", "没有可判断的线索，归入默认域「{label}」", "No clue to go by; filed under the default domain \"{label}\""),
    // Chat sub-agents whose follow-up turn could not run (chat_followup.rs): main-session notice.
    // Dispatches (crate::work::dispatch): refusals returned to the chat model and shown on the row.
    ("dispatch.refused.unknown_run", "本轮不能派活（运行未登记或已结束）", "This turn cannot dispatch (unregistered or finished run)"),
    ("dispatch.refused.paused", "主人已暂停派活（设置 → 执行器），恢复后再派", "The owner paused dispatching (Settings → Runners); try again once it is resumed"),
    ("dispatch.refused.empty", "items 至少要有 1 项", "items needs at least 1 entry"),
    ("dispatch.refused.one_target", "todo_id、topic_id、new 必须且只能填一个", "Give exactly one of todo_id, topic_id and new"),
    ("dispatch.refused.message", "缺少 message：写清这一件要做什么", "message is missing: say what this item should do"),
    ("dispatch.refused.message_long", "message 不能超过 {max} 字，背景放到 new.context", "message is limited to {max} characters; put background into new.context"),
    ("dispatch.refused.title", "缺少 new.title", "new.title is missing"),
    ("dispatch.refused.acceptance", "new.acceptance 需要 {min}–{max} 条可核对的验收陈述", "new.acceptance needs {min}-{max} checkable statements"),
    ("dispatch.refused.todo_missing", "找不到待办 {id}", "Todo {id} was not found"),
    ("dispatch.refused.todo_ambiguous", "待办 {id} 在多个工作区里都有，无法确定是哪一条", "Todo {id} exists in several workspaces; it is not clear which one is meant"),
    ("dispatch.refused.todo_closed", "这条待办已完成或已拒绝，请先重新打开", "This todo is done or rejected; reopen it first"),
    ("dispatch.refused.topic_missing", "topic_id 不是当前话题的子话题", "topic_id is not a child thread of this conversation"),
    ("dispatch.refused.no_session", "这个子话题还没有可以继续的会话，请重试原来那条或用 new 新开", "This child thread has no session to continue yet; retry the earlier message or open a new one with new"),
    ("dispatch.refused.reclaimed", "这个会话的工作目录已清理，不能继续，请用 new 新开", "This session's working directory was cleaned up, so it cannot continue; open a new one with new"),
    ("dispatch.refused.use_todo", "本轮关联了未完成的待办，请改用 todo_id={id}，让它在那条待办里做", "This turn is linked to an open todo; use todo_id={id} so the work happens in that todo"),
    ("dispatch.refused.workspace_conflict", "归哪个工作区有冲突，请让主人在这些里选一个：{candidates}", "The workspace is contradictory; let the owner pick one of: {candidates}"),
    ("dispatch.refused.runner", "执行器 {runner} 没有开启「允许派活」（设置 → 执行器）", "The runner {runner} does not allow dispatched work (Settings → Runners)"),
    ("dispatch.refused.runner_unavailable", "执行器 {runner} 现在不可用（{error}）", "The runner {runner} is unavailable right now ({error})"),
    ("dispatch.refused.already_waiting", "已经有一条派给它的指令在等名额，等它开始后再派", "Another message for it is still waiting for a free slot; dispatch again once that one has started"),
    ("dispatch.refused.not_lead", "member 只能在小队组长的话题里使用", "member only works in the topic of a crew's lead"),
    ("dispatch.refused.one_member", "派给 member 的这一项不能同时填 todo_id、topic_id 或 new", "An item with member cannot also have todo_id, topic_id or new"),
    ("dispatch.refused.member_only", "汇报回合只能派给小队的队员（member）", "A report turn can only send work to the crew's members (member)"),
    ("dispatch.refused.member_missing", "小队里没有队员 {id}，可选：{members}", "The crew has no member {id}; choose one of: {members}"),
    ("dispatch.refused.member_acceptance", "acceptance 需要 {min}–{max} 条可核对的验收陈述", "acceptance needs {min}-{max} checkable statements"),
    ("dispatch.refused.use_member", "这是小队队员的子话题，请改用 member={id}", "This child thread belongs to a crew member; use member={id}"),
    ("dispatch.refused.one_job", "同一轮派出的步骤属于同一件活 {id}，不能换成别的", "The steps sent in one turn belong to one job, {id}"),
    ("dispatch.refused.repo_missing", "小队没有仓库 {id}，可选：{repos}", "The crew has no repository {id}; choose one of: {repos}"),
    ("dispatch.refused.repo_needed", "小队有几个仓库，这一步要写明 repo，可选：{repos}", "The crew has several repositories; say which one this step is for with repo: {repos}"),
    ("dispatch.refused.job_missing", "这个小队没有活 {id}", "The crew has no job {id}"),
    ("dispatch.refused.step_gap", "前面一步没有被接受，这一步也没有派出；改好后按顺序一起重派", "A step before this one was not accepted, so this one was not sent either; fix it and send them again in order"),
    ("dispatch.refused.crew_rework", "这个队员在这件活里已经自动返工 {max} 次，不能再派；向主人说明卡在哪里，等主人决定", "This member was already sent back {max} times in this job; tell the owner where it is stuck and wait for a decision"),
    ("dispatch.refused.crew_busy", "{member}正在用这份代码，等它结束再说", "{member} is using this code right now; wait until it has finished"),
    ("dispatch.refused.crew_reclaimed", "这件活的代码目录已清理，不能继续，请作为新的一件活开始", "This job's code directory was cleaned up; start it as a new job"),
    ("dispatch.refused.crew_no_worktree", "这件活的第一个会话没有留下代码目录和分支，后面的队员接不上，请作为新的一件活开始", "This job's first session left no code directory and branch to go on with; start it as a new job"),
    ("crew.other_member", "另一位队员", "Another member"),
    ("crew.blocked.no_verdict", "{member}没有写检查结论", "{member} gave no verdict"),
    ("crew.blocked.not_passed", "{member}检查没通过", "{member} did not pass it"),
    ("crew.blocked.taken_over", "主人接手了{member}这一步", "The owner took over {member}'s step"),
    ("crew.blocked.stopped", "{member}被停止了", "{member} was stopped"),
    ("crew.blocked.failed", "{member}没有完成", "{member} did not finish"),
    ("crew.blocked.deleted", "小队已删除", "The crew was deleted"),
    ("crew.blocked.removed", "这名队员已移除", "The member was removed"),
    ("crew.note.after", "等{member}", "after {member}"),
    ("crew.note.queued", "排队中", "queued"),
    ("crew.note.not_passed", "没通过", "not passed"),
    ("crew.note.back", "返工 {n}", "rework {n}"),
    ("crew.external_lead", "当前执行器不能给小队派活，换成内置引擎后队员才会开始", "This runner cannot send work to the crew; switch to a built-in engine first"),
    ("err.crew_not_found", "找不到这个小队，请刷新后重试", "Crew not found; refresh and try again"),
    ("err.crew_repo", "请选择一个已登记的 Git 仓库", "Choose a registered git repository"),
    ("err.crew_repos", "不能加仓库「{name}」：只能加本工作区已登记、队里还没有、名字也不重复的 Git 仓库，最多 {max} 个。可以加的：{names}", "The repository \"{name}\" cannot be added: only registered git repositories of this workspace that are not in the crew yet and have a name of their own, {max} at most. Could be added: {names}"),
    ("crew.which_repo", "这件事是哪个仓库的？{names}", "Which repository is this for? {names}"),
    ("err.crew_name", "小队名字需要 1–20 个字", "The crew's name needs 1-20 characters"),
    ("err.crew_brief", "小队说明不能超过 2000 字", "The crew's brief is limited to 2000 characters"),
    ("err.crew_members", "队员最多 8 名", "A crew has at most 8 members"),
    ("err.crew_member_missing", "没有队员 {id}", "There is no member {id}"),
    ("err.crew_talk", "它没能回答：{error}", "It could not answer: {error}"),
    ("err.crew_talk_text", "消息需要 1–2000 个字", "A message has 1-2000 characters"),
    ("err.crew_member", "队员信息无效：id 用小写字母、数字、- 或 _ 且不重复，名字 1–20 个字，职责不超过 2000 字", "Invalid member: ids are unique and use lower-case letters, digits, - or _; names have 1-20 characters, duties at most 2000"),
    ("dispatch.refused.invalid", "参数无效：{error}", "Invalid arguments: {error}"),
    ("dispatch.read.one_target", "todo_id 和 topic_id 必须且只能填一个", "Give exactly one of todo_id and topic_id"),
    ("dispatch.read.no_session", "它还没有会话记录", "It has no session yet"),
    ("dispatch.unreachable", "连不上 Zeno 服务，派活可能已经送达；先用 zeno_work_overview 核对，再决定要不要重发", "The Zeno service did not answer and the work may already have been accepted; check with zeno_work_overview before sending it again"),
    ("dispatch.card_reason", "Ask Zeno 派出的任务", "Work dispatched by Ask Zeno"),
    ("dispatch.queue_paused", "会话的排队已暂停，恢复后继续", "The session's queue is paused; it continues once resumed"),
    ("dispatch.plan_approved", "按方案做", "Go ahead with the plan"),
    ("dispatch.adopted", "对话中派出的任务", "Work started from the conversation"),
    ("dispatch.lost.interrupted", "启动时被 Zeno 重启打断，没有自动重发", "A Zeno restart interrupted the start; it was not sent again"),
    ("dispatch.lost.session_gone", "会话记录已不存在", "The session record no longer exists"),
    ("err.dispatch_not_found", "找不到这条派发记录", "This dispatch was not found"),
    ("err.child_not_found", "找不到这个子话题", "This child thread was not found"),
    ("err.dispatch_starting", "正在启动，请稍后再停", "It is just starting; stop it in a moment"),
    ("err.dispatch_ended", "这一条已经结束", "This one has already ended"),
    ("err.dispatch_not_retryable", "只有失败、没启动或已停止的可以重试", "Only failed, not started or stopped work can be retried"),
    ("err.dispatch_retried", "这一条已经重试过了", "This one has already been retried"),
    ("err.child_title", "标题需要 1–60 字", "The title needs 1-60 characters"),
    ("err.child_title_todo", "待办的子话题用待办的标题，请到待办里改", "A todo's child thread is named by the todo; rename the todo instead"),
    // Scheduled tasks (work/scheduled.rs, ask/scheduled.rs).
    ("err.schedule_prompt", "请写清要做什么（最多 {max} 字）", "Say what to do (at most {max} characters)"),
    ("err.schedule_title", "标题最多 {max} 个字", "The title can have at most {max} characters"),
    ("err.schedule_repeat", "时间设置无效：时间写 HH:MM，日期时间写 YYYY-MM-DDTHH:MM，星期 1–7，日期 1–31，间隔 5–10080 分钟", "Invalid time: use HH:MM for a time, YYYY-MM-DDTHH:MM for a date and time, weekdays 1-7, days 1-31, an interval of 5-10080 minutes"),
    ("err.schedule_past", "这个时间已经过了（现在是 {now}），请选一个以后的时间", "That time has passed (it is {now} now); choose a later one"),
    ("err.schedule_domain_fixed", "这个任务已经有对话了，不能再换工作区；可以新建一个任务", "This task already has a conversation, so its workspace can no longer change; create a new task instead"),
    ("err.schedule_engine", "引擎选择无效", "Invalid engine choice"),
    ("schedule.not_found", "找不到这个定时任务，请刷新后重试", "This scheduled task was not found; refresh and try again"),
    ("schedule.busy", "它的对话正在进行，等这一轮结束后再运行", "Its conversation is running; try again when this reply has ended"),
    ("schedule.interrupted", "运行时被 Zeno 重启打断", "Interrupted by a restart of Zeno"),
    ("schedule.crashed", "运行时出现内部错误", "An internal error ended the run"),
    ("schedule.done", "定时任务已完成", "Scheduled task finished"),
    ("schedule.failed", "定时任务没有完成", "Scheduled task failed"),
    ("schedule.unknown_run", "只有主人在控制台的当前一轮对话可以管理定时任务；请主人到控制台的「定时任务」页设置", "Only the owner's current console turn can manage scheduled tasks; ask the owner to use the Scheduled tasks page of the console"),
    ("schedule.list_only", "定时任务运行时只能查看，不能新建、修改或删除定时任务", "A scheduled run can only list scheduled tasks, not create, change or delete them"),
    ("schedule.action", "action 必须是 list / create / update / delete 之一", "action must be one of list / create / update / delete"),
    ("schedule.unreachable", "连不上 Zeno 服务，操作可能已经生效；先用 action=list 核对，再决定要不要重试", "The Zeno service did not answer and the change may already have been made; check with action=list before trying again"),
    ("subagents.done.title", "{n} 件派出的任务已结束", "{n} dispatched items have ended"),
    ("subagents.done.why.interrupted", "原对话里的自动跟进被 Zeno 重启打断，结果改发到这里；请在各自的子话题里查看结果。", "The automatic follow-up in the original conversation was interrupted by a Zeno restart, so the results are posted here; see each result in its child thread."),
    ("subagents.done.why.followup_failed", "原对话里的自动跟进没能完成（{error}），请在各自的子话题里查看结果。", "The automatic follow-up in the original conversation failed ({error}); see each result in its child thread."),
    // Health alerts (health.rs).
    // Plugin packages (plugin_package.rs) and the WeChat collector plugin (sync/plugin.rs, config_api/validate.rs, wechat_api.rs).
    ("plugin.not_installed", "还没有安装采集插件，请在「设置 → 数据源 → 微信 → 采集插件」安装插件包", "No collector plugin is installed; install a plugin package in Settings → Sources → WeChat → Collector plugin"),
    ("plugin.zip_too_large", "插件包过大（上限 64 MB），请确认选对了文件", "The plugin package is too large (limit 64 MB); check that you chose the right file"),
    ("plugin.not_zip", "这个文件不是有效的 zip 插件包，或者已经损坏，请重新下载后再试", "This file is not a valid zip package or is damaged; download it again"),
    ("plugin.no_descriptor", "这不是 Zeno 插件包：zip 里没有 plugin.json，请确认选对了文件", "This is not a Zeno plugin package: the zip has no plugin.json; check that you chose the right file"),
    ("plugin.bad_descriptor", "插件包的说明文件 plugin.json 无效（{field}），请向提供者索取新的插件包", "The package's plugin.json is invalid ({field}); ask whoever gave you the package for a new one"),
    ("plugin.incompatible", "这个插件包与当前的 Zeno 不兼容：{key} 必须是 {want}，实际为「{got}」。请更新 Zeno 或换一个插件包", "This package does not work with this Zeno: {key} must be {want}, got \"{got}\". Update Zeno or get another package"),
    ("plugin.is_runner", "这是任务执行器插件包，请在「设置 → 执行器」安装", "This is a task runner plugin package; install it in Settings → Runners"),
    ("plugin.is_collector", "这是微信采集插件包，请在「设置 → 数据源 → 微信 → 采集插件」安装", "This is a WeChat collector plugin package; install it in Settings → Sources → WeChat → Collector plugin"),
    ("plugin.wrong_system", "这个插件包适用于 {want}，这台电脑是 {have}，请换用对应的插件包", "This package is for {want}, but this computer is {have}; get the package for this computer"),
    ("plugin.too_many_files", "插件包里的文件太多（上限 64 个），未安装", "The package holds too many files (limit 64); not installed"),
    ("plugin.unpacked_too_large", "插件包解压后过大（上限 256 MB），未安装", "The package is too large when unpacked (limit 256 MB); not installed"),
    ("plugin.bad_path", "插件包里有不允许或重复的文件名「{path}」，请向提供者索取新的插件包", "The package has a file name that is not allowed or appears twice: \"{path}\"; ask for a new package"),
    ("plugin.unlisted_file", "插件包里多了一个清单之外的文件「{path}」，可能被改动过，请重新下载", "The package holds a file its list does not name: \"{path}\". It may have been changed; download it again"),
    ("plugin.missing_file", "插件包缺少文件「{path}」，请重新下载", "The package lacks the file \"{path}\"; download it again"),
    ("plugin.changed_file", "插件包里的文件「{path}」与校验值不符，可能损坏或被改动过，请重新下载", "The file \"{path}\" does not match its checksum. It may be damaged or changed; download the package again"),
    ("plugin.not_confirmed", "这个插件包与你刚才确认的不是同一个文件，请重新选择并确认", "This package is not the file you confirmed; choose it again and confirm"),
    ("plugin.package_mismatch", "程序报告的 id 或版本与 plugin.json 不一致", "the program reports another id or version than plugin.json"),
    ("plugin.install_refused", "插件没有通过安装检查，未安装：{error}", "The plugin did not pass the installation check and was not installed: {error}"),
    ("plugin.upgrade_refused", "新版本没有通过安装检查，继续使用原来的版本：{error}", "The new version did not pass the installation check; the current version stays in use: {error}"),
    ("plugin.prefix_changed", "没有升级，继续使用原来的版本：新版本把消息 ID 前缀从 {old} 改成了 {new}，同一个插件的前缀不能在版本之间改变，请向提供者索取新的插件包", "Not upgraded; the current version stays in use: the new version changes the message id prefix from {old} to {new}, which must not change between versions of a plugin. Ask whoever gave you the package for a new one"),
    ("plugin.install_failed", "无法写入插件文件，未安装：{error}", "Cannot write the plugin files; not installed: {error}"),
    ("plugin.busy", "插件正在安装或卸载，请稍后再试", "A plugin is being installed or removed; try again shortly"),
    ("plugin.uninstall_enabled", "采集插件还在使用中，请先关闭「使用采集插件」并保存，再卸载", "The collector plugin is still switched on; switch it off and save, then uninstall"),
    ("plugin.uninstall_failed", "无法删除插件文件，请稍后重试：{error}", "Cannot delete the plugin files; try again later: {error}"),
    ("plugin.bad_options", "采集插件的选项无效：最多 8 项，每项是不超过 1000 字的单行文本", "Invalid collector plugin options: at most 8, each a single line of up to 1000 characters"),
    ("plugin.state_dir", "无法创建采集插件的私有目录 state/plugins/wechat：{error}", "Cannot create the collector plugin's private directory state/plugins/wechat: {error}"),
    ("plugin.timeout", "插件 {step} 超时（{secs} 秒）", "Plugin {step} timed out ({secs} s)"),
    ("plugin.exit", "插件 {step} 失败（exit {code}）：{detail}", "Plugin {step} failed (exit {code}): {detail}"),
    ("plugin.too_large", "插件 {step} 的输出过大（上限 8 MB）", "Plugin {step} returned too much output (limit 8 MB)"),
    ("plugin.not_json", "插件 {step} 的输出不是有效的 JSON 对象", "Plugin {step} did not return a valid JSON object"),
    ("plugin.unnamed_error", "采集插件 {step} 报告了错误，但没有说明原因", "Collector plugin {step} reported an error without a message"),
    ("plugin.manifest_mismatch", "插件不兼容：manifest 的 {key} 必须是 {want}，实际为「{got}」", "Incompatible plugin: manifest {key} must be {want}, got \"{got}\""),
    ("plugin.bad_id", "采集插件 manifest 的 id 无效（仅限小写字母、数字与 -，最长 48 位）", "Invalid id in the collector plugin manifest (lowercase letters, digits and -, 48 at most)"),
    ("plugin.bad_state", "采集插件 check 返回了未知状态", "Collector plugin check returned an unknown state"),
    ("plugin.bad_page", "采集插件 pull 没有返回 messages 数组，本页未采用", "Collector plugin pull returned no messages array; the page was not used"),
    ("plugin.bad_search", "采集插件 search 没有返回 messages 数组", "Collector plugin search returned no messages array"),
    ("plugin.bad_cursor", "采集插件 pull 返回的 cursor 无效（必须是不超过 64 KB 的对象），本页未采用", "Collector plugin pull returned an invalid cursor (an object of at most 64 KB is required); the page was not used"),
    ("plugin.no_progress", "采集插件声称还有更多消息，但没有返回消息，也没有移动 cursor", "The collector plugin says there is more but returned no messages and the same cursor"),
    ("plugin.write_failed", "采集插件的消息未能处理或写入，下次同步会重试：{error}", "Messages from the collector plugin could not be processed or written; the next sync retries: {error}"),
    ("plugin.skipped_rows", "采集插件返回的 {n} 条消息缺少必填字段或格式无效，已跳过", "Skipped {n} messages from the collector plugin with missing or invalid required fields"),
    ("plugin.mentions_unknown", "「仅 @ 我」会话有 {n} 条消息无法判断是否 @ 你，已跳过且不会补收：请在 config/events.json 的 triage_prescreen.self_aliases 填写你在群里的称呼", "Skipped {n} messages from mention-only chats for good, because nothing tells whether they mention you: add your group names to triage_prescreen.self_aliases in config/events.json"),
    ("plugin.no_alias", "你设置了「仅 @ 我」会话，但没有填写自己在群里的称呼；如果插件不提供 @ 信息，这些会话的消息会全部跳过。请在 config/events.json 的 triage_prescreen.self_aliases 填写", "You have mention-only chats but no name of yours to look for; unless the plugin reports mentions itself, every message of those chats is skipped. Add your group names to triage_prescreen.self_aliases in config/events.json"),
    ("plugin.bad_policy", "微信隐私策略里有无效的正则：为安全起见，采集插件的会话按「不采集」处理，请在「设置 → 数据源 → 微信」修正", "The WeChat privacy policy has an invalid pattern: chats from the collector plugin are treated as denied until it is fixed in Settings → Sources → WeChat"),
    // Move of the WeChat privacy policy (wechat_policy/migration.rs).
    ("policy.not_migrated", "微信隐私规则还没有移到新位置 config/wechat_policy.json{why}。在此之前微信功能暂停，不会按默认规则采集；重新启动 Zeno 会自动重试，也可以运行 zeno-runtime migrate-wechat-policy 查看", "The WeChat privacy rules have not been moved to their new place config/wechat_policy.json yet{why}. Until then WeChat is paused instead of collecting with the default rules; restarting Zeno tries again, or run zeno-runtime migrate-wechat-policy to look into it"),
    ("policy.reader_removed", "Zeno 不再自带微信读取功能，现在只处理队列目录里的微信消息。要继续自动采集，请在「设置 → 数据源 → 微信 → 采集插件」安装并启用采集插件", "Zeno no longer has a built-in WeChat reader; only messages in the queue folder are processed now. To keep collecting automatically, install and enable a collector plugin in Settings → Sources → WeChat → Collector plugin"),
    ("plugin.range", "微信「{label}」必须在 {min} 到 {max} 之间", "WeChat \"{label}\" must be between {min} and {max}"),
    ("plugin.owner_only", "采集插件会以主人身份运行本机程序，只能由主人在「设置 → 数据源 → 微信 → 采集插件」中安装和设置；请去掉 config.plugin", "A collector plugin runs a local program as the owner, so only the owner can install and set it in Settings → Sources → WeChat → Collector plugin; remove config.plugin"),
    // Task runner plugin packages (runners/package.rs).
    ("runner_plugin.files_missing", "执行器插件「{id}」的程序文件不存在，请在「设置 → 执行器」重新安装插件包", "The program of runner plugin \"{id}\" is missing; install its package again in Settings → Runners"),
    ("runner_plugin.state_dir", "无法创建执行器插件「{id}」的数据目录：{error}", "Cannot create the data folder of runner plugin \"{id}\": {error}"),
    ("runner_plugin.bad_entry", "config/runtime.json 里已有的执行器「{id}」配置无效：{error}", "the existing entry \"{id}\" in config/runtime.json is invalid: {error}"),
    ("runner_plugin.not_package", "执行器「{id}」不是通过插件包安装的，无法卸载", "Runner \"{id}\" was not installed from a package, so it cannot be uninstalled"),
    ("runner_plugin.uninstall_active", "「{id}」是当前的默认执行器，请先改用其他执行器并保存，再卸载", "\"{id}\" is the default runner; choose another one and save, then uninstall"),
    ("health.source_auth", "数据源 {name} 认证失败，需要你处理：{error}。请到「设置 → 数据源」更新密码或令牌（Keychain）。", "Data source {name} failed to authenticate and needs you: {error}. Update the password or token in Settings → Sources (Keychain)."),
    ("health.source_setup", "数据源 {name} 需要你完成一次性设置：{error}。请打开「设置 → 数据源」查看步骤。", "Data source {name} needs a one-time setup by you: {error}. Open Settings → Sources to see the steps."),
    ("health.source_offline", "数据源 {name} 连不上（已 {n} 次），可能不在内网或网络断开，恢复后会自动继续：{error}", "Data source {name} is unreachable ({n} runs) — maybe off the intranet or offline; it resumes on its own: {error}"),
    ("health.source_failing", "数据源 {name} 连续 {n} 次异常（{status}）：{error}", "Data source {name} failed {n} runs in a row ({status}): {error}"),
    ("health.brain_failing", "AI 引擎（{runner}）连续失败 {n} 次：{error}", "AI engine ({runner}) failed {n} times in a row: {error}"),

    ("chat.main_title", "问 Zeno", "Ask Zeno"),

    // Feishu cards.
    ("card.truncated", "（内容较长，已截断；完整内容请在桌面端查看）", "(Truncated — open the desktop app for the full content)"),
    ("card.reply_truncated", "（回复较长，已截断；完整内容请在桌面端的「问 Zeno」里查看）", "(Reply truncated — see Ask Zeno on desktop for the full text)"),
    ("card.worktree_branch", "**Worktree 分支**：`{branch}`", "**Worktree branch**: `{branch}`"),
    ("card.session_id", "**会话 ID**：`{id}`", "**Session ID**: `{id}`"),
    ("card.link", "**链接**：{link}", "**Link**: {link}"),
    ("card.status_footer", "状态：{badge}", "Status: {badge}"),
    ("card.thinking.title", "Zeno 正在思考…", "Zeno is thinking…"),
    ("card.thinking.body", "正在检索上下文并组织回复，请稍候。", "Gathering context and composing a reply, one moment."),
    ("card.error.title", "Zeno 执行受阻", "Zeno hit a problem"),
    ("card.reminder.overdue", "Zeno 逾期提醒", "Zeno: overdue"),
    ("card.reminder.soon_15m", "Zeno 即将开始（15 分钟内）", "Zeno: starting within 15 min"),
    ("card.reminder.soon_60m", "Zeno 提前 1 小时提醒", "Zeno: starting within 1 hour"),
    ("card.reminder.due", "Zeno 到期提醒", "Zeno: due reminder"),
    ("card.btn.done", "标记完成", "Mark done"),
    ("card.btn.snooze_1h", "延后 1 小时", "Snooze 1 hour"),
    ("card.rejected", "已驳回", "Rejected"),
    ("card.pending", "待你审批", "Awaiting your approval"),
    ("card.task", "**任务**：{text}", "**Task**: {text}"),
    ("card.repo", "**仓库**：`{repo}`", "**Repo**: `{repo}`"),
    ("card.btn.reject", "驳回", "Reject"),
    ("card.btn.reject_all", "全部驳回", "Reject all"),
    ("card.btn.approve_write", "批准落盘", "Approve & save"),
    ("card.status_line", "**状态**：{status}", "**Status**: {status}"),
    ("card.session.no_summary", "（会话未输出最终文本总结，请在控制台查看详情）", "(The session produced no final summary — see the console for details)"),
    ("card.session.conclusion", "**执行结论**：\n{text}", "**Outcome**:\n{text}"),
    ("card.session.finished_footer", "结果也在「问 Zeno」里，可直接在此回复追问或确认闭环。", "Also posted in Ask Zeno — reply here to follow up or close it out."),
    ("card.session.finished_title", "任务会话已结束 · {status}", "Task session finished · {status}"),
    ("card.evo.memory", "长期记忆更新", "Long-term memory update"),
    ("card.evo.note", "Obsidian 笔记修改", "Obsidian note edit"),
    ("card.evo.skill", "Skill 进化", "Skill evolution"),
    ("card.evo.approved", "已批准落盘", "Approved & saved"),
    ("card.evo.partial", "部分批准", "Partially approved"),
    ("card.evo.proposal", "**提案**：{text}", "**Proposal**: {text}"),
    ("card.evo.scope", "**范围**：`{scope}` · **目标**：`{target}` / `{section}`", "**Scope**: `{scope}` · **Target**: `{target}` / `{section}`"),
    ("card.evo.reason", "**原因**：{text}", "**Reason**: {text}"),
    ("card.evo.content_n", "**待写入内容（{n} 条）**", "**Content to write ({n} items)**"),
    ("card.evo.content", "**待写入内容**", "**Content to write**"),
    ("card.evo.applied", "**已写入**：`{path}`", "**Written to**: `{path}`"),
    ("card.evo.multi_hint", "含多条记忆变更：请去控制台审阅（「设置 → 记忆与技能」逐条批准）", "Contains several memory changes: review them in the console (Settings → Memory & skills) one by one"),
    ("card.evo.clipped_hint", "内容较长，请在桌面端「进化」面板审阅全文后批准", "Content is long: review the full text in the desktop Evolution panel before approving"),
    ("card.hook.sub", "入站 Webhook · {domain}", "Inbound webhook · {domain}"),
    ("card.hook.footer", "已写入「问 Zeno」，可直接在此回复追问或排查。", "Also posted in Ask Zeno — reply here to follow up or investigate."),
    ("card.test.title", "Zeno 飞书私人助理已连通", "Zeno Feishu assistant connected"),
    ("card.test.body", "这条测试卡片来自本机 Zeno Rust 后端。\n\n- 直接在单聊里发送消息即可和 **Zeno** 对话（支持全域名问答与待办读写）\n- 输入 `/today`、`/status` 可速查今日队列\n- 15 分钟提醒与任务完成通知会推送至此",
        "This test card comes from the Zeno Rust backend on this machine.\n\n- Send a direct message to talk to **Zeno** (questions and todos across all domains)\n- Use `/today`, `/status` for quick views of today's queue\n- 15-minute reminders and finished-session notices are pushed here"),

    // Feishu bot replies.
    ("bot.all_domains", "全域视角", "All domains"),
    ("bot.registry_unreadable", "无法读取域配置。", "Could not read the domain configuration."),
    ("bot.todos_unreadable", "无法读取待办列表。", "Could not read the todo list."),
    ("bot.status.focus", "当前聚焦域：**{domain}**\n", "Current focus: **{domain}**\n"),
    ("bot.status.domain_line", "- **{label}** (`{id}`)：未完成 {open} 项（P0: {p0} · 逾期: {overdue}）", "- **{label}** (`{id}`): {open} open (P0: {p0} · overdue: {overdue})"),
    ("bot.today.due", " · 截止 {due}", " · due {due}"),
    ("bot.today.list", "**{title}（{n} 条）**\n{rows}", "**{title} ({n})**\n{rows}"),
    ("bot.today.triage", "待你拍板", "Needs your decision"),
    ("bot.today.triage_empty", "**待你拍板**：当前清空 ✨", "**Needs your decision**: all clear ✨"),
    ("bot.today.active", "进行中 / 高优", "In progress / high priority"),
    ("bot.help", "直接发任意问题即可和 **Zeno** 对话（在桌面端的「问 Zeno」里也能看到并接着聊）。\n\n**快捷指令**：\n- `/today`：今日待拍板与高优待办速览\n- `/status`：各域待办数量\n- `/evo`：把所有待审批记忆/Skill 进化提案推送到这里审批\n- `/domain <域|all> [问题]`：切换聚焦域或带域直接提问（可用域：{domains}）\n- `/zeno` `/eng` `/concierge` + 问题：按需切换 Zeno / 研发顾问 / 个人管家角色\n- `/help`：显示本说明",
        "Send any question to talk to **Zeno** (the chat is also listed in Ask Zeno on desktop).\n\n**Quick commands**:\n- `/today`: today's decisions and high-priority todos\n- `/status`: todo counts per domain\n- `/evo`: push every pending memory / skill proposal here\n- `/domain <domain|all> [question]`: switch focus or ask within a domain (domains: {domains})\n- `/zeno` `/eng` `/concierge` + question: switch between Zeno / engineering advisor / concierge personas\n- `/help`: show this help"),
    ("bot.title", "Zeno 私人助理", "Zeno assistant"),
    ("bot.text_only", "目前仅支持文字消息，请直接发送文字问题或指令（发送 `/help` 查看说明）。", "Only text messages are supported — send a question or command (`/help` for help)."),
    ("bot.help.title", "Zeno 私人助理指令", "Zeno assistant commands"),
    ("bot.status.title", "Zeno 状态总览", "Zeno status"),
    ("bot.today.title", "今日聚焦速览", "Today at a glance"),
    ("bot.evo.batch_title", "待审批记忆与 Skill 提案", "Memory & skill proposals awaiting approval"),
    ("bot.evo.batch_empty", "当前没有待审批的进化提案 ✨", "No evolution proposals awaiting approval ✨"),
    ("bot.domain.unknown", "未识别的域：`{domain}`。发送 `/help` 查看可用域。", "Unknown domain: `{domain}`. Send `/help` to list domains."),
    ("bot.domain.restricted", "当前私人助理已关闭跨域访问，仅允许域：**{label}**（`{id}`）。", "Cross-domain access is disabled for this assistant; only **{label}** (`{id}`) is allowed."),
    ("bot.domain.switched.title", "已切换聚焦域", "Focus switched"),
    ("bot.domain.switched", "后续对话默认聚焦：**{label}**（仍可跨域查阅，发送 `/domain all` 切回全域）。", "Conversations now focus on **{label}** (other domains stay readable; send `/domain all` to switch back)."),
    ("bot.footer", "Zeno · {sub}", "Zeno · {sub}"),
    ("bot.footer_model", "Zeno · {sub} · {model} · {dur}s", "Zeno · {sub} · {model} · {dur}s"),
    ("bot.reply_failed", "本次对话未能生成回复，请稍后重试。", "No reply could be generated this time, please try again later."),
    ("bot.approved_unreadable", "提案已批准，但无法读取最新状态", "Proposal approved, but its latest state could not be read"),
    ("bot.proposal_missing", "提案不存在或无法读取", "Proposal not found or unreadable"),
    ("bot.reject_noop", "驳回未生效（当前状态：{status}）：{error}", "Rejection had no effect (current status: {status}): {error}"),
    ("bot.reject_not_allowed", "提案状态不允许驳回", "The proposal can no longer be rejected"),
    ("bot.approve_failed", "批准失败：{error}", "Approval failed: {error}"),
    ("bot.snoozed", "已延后至 {target} ⏰", "Snoozed until {target} ⏰"),
    ("bot.snooze_failed", "延后失败", "Snooze failed"),
    ("bot.done", "已标记完成 ✅", "Marked done ✅"),
    ("bot.update_failed", "更新失败", "Update failed"),
    ("bot.card_restricted", "当前私人助理已关闭跨域访问，仅允许域「{domain}」。该卡片属于其他域或无法确认归属，已拒绝执行。", "Cross-domain access is disabled for this assistant (only \"{domain}\" is allowed). This card belongs to another domain or its domain is unknown, so it was not executed."),
    ("bot.evo_reject_failed", "驳回提案失败", "Rejecting the proposal failed"),
    ("bot.evo_approve_failed", "批准提案失败", "Approving the proposal failed"),


    // sources.json loader (sources::reject_legacy).
    ("sources.err.legacy", "{source}：仍是旧的 `domains` 格式；重启 Zeno 即可自动迁移，或运行 `zeno-runtime migrate-sources --apply`（若重启后仍如此，运行 `zeno-runtime migrate-sources` 查看原因）", "{source}: still in the old `domains` layout; restart Zeno to migrate it automatically, or run `zeno-runtime migrate-sources --apply` (if it stays, `zeno-runtime migrate-sources` shows what blocks it)"),
    // Generated todo Markdown (`todos::Todos::template` and missing-section headings; never rewrites existing ones).
    ("todo.h.triage", "## 🔴 待确认（Triage — 由 Zeno 自动采集，等你点头）", "## 🔴 Needs decision (Triage — collected by Zeno, awaiting your OK)"),
    ("todo.h.active", "## 🟡 进行中 / 今日重点", "## 🟡 In progress / Today"),
    ("todo.h.later", "## 🟢 后续排期", "## 🟢 Later"),
    ("todo.h.done", "## ✅ 近期已完成 / 自动过滤", "## ✅ Recently done / Auto-filtered"),
    ("todo.file_title", "# {label} 待办", "# {label} todos"),
    ("todo.file_scope", "> 仅存放「{label}」域（`{domain}`）的事项。", "> Only items of the \"{label}\" domain (`{domain}`)."),
    ("todo.archive_title", "# {domain} 已归档待办（{month}）", "# {domain} archived todos ({month})"),
    ("todo.ungrouped", "未分组", "Ungrouped"),
];

fn pick(row: &(&'static str, &'static str, &'static str), locale: Locale) -> &'static str {
    if locale == Locale::En && !row.2.is_empty() { row.2 } else { row.1 }
}

fn lookup(key: &str) -> Option<&'static (&'static str, &'static str, &'static str)> { CATALOG.iter().find(|(k, _, _)| *k == key) }

/// Translates `key` and fills `{name}` placeholders. Never panics: a missing en text falls back to zh-CN, an
/// unknown key yields the key itself, unused args are ignored and unknown placeholders are left as written.
pub fn tr(locale: Locale, key: &str, args: &[(&str, &str)]) -> String {
    fill(lookup(key).map_or(key, |row| pick(row, locale)), args)
}

/// Fills `{name}` placeholders of `template` in one pass: unknown placeholders and other braces stay as written and a
/// substituted value is never expanded again.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') { return template.to_string(); }
    // Single pass, so a substituted value that itself contains `{name}` is never expanded again.
    let (mut out, mut rest) = (String::with_capacity(template.len() + 32), template);
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let hit = tail.find('}').and_then(|close| args.iter().find(|(n, _)| *n == &tail[..close]).map(|(_, v)| (close, *v)));
        match hit {
            Some((close, v)) => { out.push_str(v); rest = &tail[close + 1..]; }
            None => { out.push('{'); rest = tail; }
        }
    }
    out.push_str(rest);
    out
}

/// [`tr`] with the effective locale of `root`.
pub fn t(root: &Path, key: &str, args: &[(&str, &str)]) -> String { tr(crate::base::locale::locale(root), key, args) }

// ---------------------------------------------------------------------------
// Markdown vocabulary shared by writers (locale-specific spelling) and parsers (every spelling).
// ---------------------------------------------------------------------------

/// `来源：` / `Source:` child-line prefixes of a todo (first = zh-CN spelling, second = en).
pub const SOURCE_PREFIXES: &[&str] = &["来源：", "Source:"];

/// Child-line prefix to write for `prefixes` (`SOURCE_PREFIXES`) in `locale`, incl. separator.
pub fn child_prefix(locale: Locale, prefixes: &[&'static str]) -> String {
    match locale { Locale::ZhCn => prefixes[0].to_string(), Locale::En => format!("{} ", prefixes[1]) }
}
/// Whether `line` contains any spelling of the given child prefix.
pub fn has_child_prefix(line: &str, prefixes: &[&str]) -> bool { prefixes.iter().any(|p| line.contains(p)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tr_fills_args_and_falls_back_without_panicking() {
        assert_eq!(tr(Locale::En, "err.invalid_locale", &[("value", "fr")]), "Invalid locale: fr (expected zh-CN or en)");
        assert_eq!(tr(Locale::ZhCn, "err.invalid_locale", &[("value", "fr")]), "locale 无效：fr（可选 zh-CN / en）");
        // Unknown key → key; missing arg → placeholder kept; extra arg ignored.
        assert_eq!(tr(Locale::En, "no.such.key", &[("x", "1")]), "no.such.key");
        assert_eq!(tr(Locale::En, "card.repo", &[]), "**Repo**: `{repo}`");
        assert_eq!(tr(Locale::ZhCn, "card.pending", &[("unused", "x")]), "待你审批");
        // Values are inserted verbatim, never re-expanded.
        assert_eq!(tr(Locale::En, "card.evo.scope", &[("scope", "{target}"), ("target", "t"), ("section", "s")]), "**Scope**: `{target}` · **Target**: `t` / `s`");
    }

    #[test]
    fn missing_english_falls_back_to_chinese() {
        assert_eq!(pick(&("k", "中文", ""), Locale::En), "中文");
        assert_eq!(pick(&("k", "中文", "English"), Locale::En), "English");
        assert_eq!(pick(&("k", "中文", "English"), Locale::ZhCn), "中文");
    }

    #[test]
    fn markdown_vocabulary_aliases() {
        assert_eq!((child_prefix(Locale::ZhCn, SOURCE_PREFIXES), child_prefix(Locale::En, SOURCE_PREFIXES)), ("来源：".to_string(), "Source: ".to_string()));
        assert!(has_child_prefix("Source: WeChat · `wx3:1`", SOURCE_PREFIXES) && has_child_prefix("来源：微信", SOURCE_PREFIXES));
    }

    #[test]
    fn catalog_keys_are_unique_and_complete() {
        let mut seen = std::collections::HashSet::new();
        for (k, zh, en) in CATALOG {
            assert!(seen.insert(*k), "duplicate key {k}");
            assert!(!zh.is_empty() && !en.is_empty(), "incomplete entry {k}");
            // Same placeholders in both languages.
            let ph = |s: &str| { let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string())).collect(); v.sort(); v };
            assert_eq!(ph(zh), ph(en), "placeholder mismatch in {k}");
        }
    }
}
