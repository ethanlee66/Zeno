//! zh-CN / en catalog for user-visible backend text (API errors, desktop notifications, Feishu cards) and the
//! fixed vocabulary of generated todo Markdown. The effective locale per data root comes from
//! [`crate::runtime::locale`]. LLM prompts live in [`crate::prompts`]; model-written content is never translated.
//!
//! Markdown is written in the root's locale but every parser accepts all spellings (see the alias helpers at
//! the end), so years of existing zh-CN todos and files written after a locale switch keep working.
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale { ZhCn, En }

impl Locale {
    /// Accepts BCP-47 / POSIX spellings (`zh-CN`, `zh_CN.UTF-8`, `zh-Hans`, `en`, `en_US` …).
    pub fn parse(raw: &str) -> Option<Self> {
        let v = raw.trim().to_ascii_lowercase();
        if v == "zh" || v.starts_with("zh-") || v.starts_with("zh_") || v.starts_with("zh.") { Some(Self::ZhCn) }
        else if v == "en" || v.starts_with("en-") || v.starts_with("en_") || v.starts_with("en.") { Some(Self::En) }
        else { None }
    }
    pub fn as_str(self) -> &'static str { match self { Self::ZhCn => "zh-CN", Self::En => "en" } }
}

/// (key, zh-CN, en). An empty `en` falls back to zh-CN; keys double as stable machine codes where noted.
const CATALOG: &[(&str, &str, &str)] = &[
    // HTTP errors (`code` = key without the `err.` prefix).
    ("err.invalid_domain", "domain 必须为 {choices} 之一", "domain must be one of {choices}"),
    ("err.invalid_id", "id 不能为空", "id is required"),
    ("err.missing_id", "id 必填", "id is required"),
    ("err.invalid_verdict", "verdict 必须为 important 或 irrelevant", "verdict must be important or irrelevant"),
    ("err.message_not_found", "本地仅保留近 7 天消息，未找到该消息", "Message not found (only the last 7 days are kept locally)"),
    ("err.domain_mismatch", "该消息不属于此域", "This message does not belong to this domain"),
    ("err.empty_message", "消息内容不能为空", "Message content must not be empty"),
    ("err.invalid_session_id", "session_id 格式无效", "Invalid session_id"),
    ("err.invalid_accent", "主题色无效：{value}", "Invalid accent: {value}"),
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
    ("err.remote_disabled", "请先启用远程访问", "Enable remote access first"),
    ("err.remote_scope_invalid", "权限无效：{value}（可选 read / operate / approve）", "Invalid scope: {value} (expected read, operate or approve)"),
    ("err.remote_device_not_found", "设备不存在或已撤销", "Device not found or already revoked"),
    ("err.remote_devices_unreadable", "设备记录 state/remote/devices.json 无法读取或写入，未做任何改动", "The device records in state/remote/devices.json cannot be read or written; nothing was changed"),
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
    ("err.domain_guard_config_malformed", "{file} 无法解析：{error}，请修复后重试", "{file} cannot be parsed: {error}; fix it and try again"),
    ("guard.hit", "「{label}」工作区的标识「{term}」", "\"{term}\" (a marker of the \"{label}\" workspace)"),
    ("err.memory_approve_guard", "无法批准：要写入全局记忆的内容含严格隔离工作区的标识（{hits}）。全局记忆会注入每个工作区的会话，不能含隔离工作区的信息；请驳回该提案，或让 Zeno 改为提议到该工作区的记忆。", "Cannot approve: the text to be written to global memory contains markers of isolated workspaces ({hits}). Global memory is injected into every workspace's sessions; reject this proposal, or have Zeno propose it to that workspace's memory instead."),
    ("err.memory_restore_guard", "无法恢复到全局记忆：该条含严格隔离工作区的标识（{hits}）。全局记忆会注入每个工作区的会话，不能含隔离工作区的信息；如仍需要，请在对应工作区的记忆里另写一条。", "Cannot restore into global memory: the line contains markers of isolated workspaces ({hits}). Global memory is injected into every workspace's sessions; if you still need it, write it again in that workspace's memory."),
    ("err.coding_loop_conflict", "编码闭环配置已在别处修改，请重新加载后再保存", "The coding loop config was changed elsewhere; reload it and save again"),
    ("err.coding_loop_patch", "patch 必须是 JSON 对象", "patch must be a JSON object"),
    ("err.coding_loop_unknown_key", "不支持修改的字段：{key}", "Unsupported field: {key}"),
    ("err.auto_mode_value", "{key} 只能是 manual 或 auto", "{key} must be manual or auto"),
    ("err.auto_mode_removed_key", "{key} 已取消：全自动执行不再设每日上限，只用「同时执行上限」（auto_mode.max_running）控制", "{key} was removed: full-auto execution has no daily limit any more; only the concurrency limit (auto_mode.max_running) applies"),
    ("err.auto_not_tracked", "该卡片不在全自动流程中", "This card is not run by full-auto mode"),
    ("err.auto_no_card", "该待办没有自动启动的任务会话", "This todo has no auto-started task session"),
    ("err.auto_send_back_action", "打回方式无效：{value}（可选 rework / manual）", "Invalid send-back action: {value} (expected rework or manual)"),
    ("err.coding_loop_type", "{key} 类型无效（应为 {expected}）", "{key} has the wrong type (expected {expected})"),
    ("err.coding_loop_range", "{key} 必须在 {min} 到 {max} 之间", "{key} must be between {min} and {max}"),
    ("err.coding_loop_unknown_domain", "未知域：{domain}", "Unknown domain: {domain}"),
    ("err.coding_loop_model_unknown", "{key}：当前任务执行器没有可用的模型 {provider} / {model}，请在执行器中启用后再选择", "{key}: the active runner does not list the model {provider} / {model}; enable it in the runner first"),
    ("err.coding_loop_unknown_runner", "未注册的任务执行器：{runner}", "Unknown task runner: {runner}"),
    ("err.coding_loop_runner_unavailable", "任务执行器 {runner} 当前不可用，无法校验所选模型；请先让该执行器可用，或只选择「执行器默认」", "The task runner {runner} is not available, so the selected model cannot be checked; make the runner available first or pick the runner default"),
    ("err.coding_loop_repo_path", "仓库路径必须是绝对路径：{path}", "Repository path must be absolute: {path}"),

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
    ("notify.session_drafted.title", "Zeno 起草了任务会话", "Zeno drafted a task session"),
    ("notify.session_drafted.sub", "待你审批", "Awaiting your approval"),
    ("auto_draft.guard.title", "已暂停自动起草 · {domain}", "Auto-drafting paused · {domain}"),
    ("auto_draft.guard.body", "{domain} 今天已自动起草 {count} 张任务卡，已暂停该域今天的自动起草，请检查是否有异常消息", "{domain} has auto-drafted {count} task cards today; auto-drafting for this domain is paused for the rest of the day. Please check for unusual messages"),
    ("auto_draft.guard.notify_title", "Zeno 暂停了自动起草", "Zeno paused auto-drafting"),
    ("auto_draft.guard.sub", "防失控保护 · 今日已达 {count} 张", "Runaway guard · {count} cards today"),
    ("auto.started.title", "已自动启动任务会话 · {repo}", "Task session auto-started · {repo}"),
    ("auto.started.body", "全自动模式启动；对外动作（发送、推送、PR、合并）仍需你确认。可在卡片上「停止」。", "Started by full-auto mode; external actions (send, push, PR, merge) still need your confirmation. Use Stop on the card to halt it."),
    ("auto.started.notify_title", "Zeno 自动启动了任务会话", "Zeno auto-started a task session"),
    ("auto.started.sub", "全自动 · 可在控制台停止", "Full-auto · stop it from the console"),
    ("auto.waiting.title", "任务会话等附件 · {repo}", "Task session waiting for files · {repo}"),
    ("auto.waiting.text", "卡片《{card}》等附件：{what}", "Card \"{card}\" is waiting for files: {what}"),
    ("auto.waiting.open", "请在微信里点开 {files}，Zeno 收到后自动开跑", "open {files} in WeChat; Zeno starts it once they arrive"),
    ("auto.waiting.pick", "请在卡片上选定 {files}", "pick {files} on the card"),
    ("auto.waiting.join", "；", "; "),
    ("auto.waiting.sep", "、", ", "),
    ("auto.waiting.notify_title", "全自动卡片在等附件", "A full-auto card is waiting for files"),
    ("auto.note.cross_domain", "目标仓库登记在其他域，跨域卡片需手动批准", "The target repository belongs to another domain; cross-domain cards need your approval"),
    ("auto.note.cross_domain_group", "跨域任务组需手动批准", "Cross-domain task groups need your approval"),
    ("auto.note.main_checkout", "目标为仓库主工作区（不建 worktree），需手动批准", "The target is the repository's main checkout (no worktree); it needs your approval"),
    ("auto.note.unregistered_target", "目标目录未登记到本域，需手动批准", "The target directory is not registered to this domain; it needs your approval"),
    ("auto.note.inferred_domain", "所属域由 Zeno 推断，需手动批准", "Zeno inferred this card's domain; it needs your approval"),
    ("auto.note.legacy", "旧版卡片需手动批准", "Cards drafted before task sessions need your approval"),
    ("auto.note.not_pending", "卡片不在待批准状态", "The card is not pending approval"),
    ("auto.note.stopped", "已停止全自动，转为手动", "Full-auto stopped; manual from now on"),
    ("auto.note.group_member", "任务组中有卡片不满足全自动条件，整组转为手动审批", "Some card of this group does not qualify for full-auto; the group needs your approval"),
    ("auto.note.domain_manual", "该域已切回手动，已移出自动队列", "The domain was switched back to manual; removed from the auto queue"),
    ("auto.note.start_refused", "自动启动被拒绝（{error}），转为手动审批", "Auto start refused ({error}); left for your approval"),
    ("auto.note.sent_back_manual", "主人打回并转为手动", "Sent back by the owner; manual from now on"),
    // Chat sub-agents (chat_spawns.rs): refusal reasons returned to the chat model (it drafts a card instead).
    ("spawn.reason", "Ask Zeno 对话派出的子任务，无需审批直接启动", "Sub-agent started by an Ask Zeno conversation without approval"),
    ("spawn.refused.unknown_run", "本轮对话不能派子任务（运行未登记或已结束），请改为起草任务卡片", "This turn cannot spawn sub-agents (unregistered or finished run); draft a task card instead"),
    ("spawn.refused.turn_limit", "本轮最多派出 {max} 个子任务，其余请起草任务卡片", "At most {max} sub-agents per turn; draft task cards for the rest"),
    ("spawn.refused.paused", "全自动队列已被主人暂停，子任务不会启动，请改为起草任务卡片", "The owner paused the auto queue, so sub-agents cannot start; draft a task card instead"),
    ("spawn.refused.runner", "当前任务执行器 {runner} 未允许派子任务（设置 → 任务会话），请改为起草任务卡片", "The active task runner {runner} does not allow sub-agents (Settings → Task sessions); draft a task card instead"),
    ("spawn.refused.runner_unavailable", "当前任务执行器 {runner} 不可用（{error}），请改为起草任务卡片", "The active task runner {runner} is unavailable ({error}); draft a task card instead"),
    ("spawn.refused.domain", "「全部」视角下无法确定子任务所属的域（目标仓库未唯一登记到某个域，本轮也没有关联待办），请改为起草任务卡片，由主人确认所属域", "In the \"All\" view the sub-agent's domain cannot be determined (the repository is not registered to exactly one domain and the turn has no linked todo); draft a task card so the owner confirms its domain"),
    ("spawn.refused.ineligible", "子任务不满足直接启动条件（{why}），请改为起草任务卡片", "The sub-agent cannot start unattended ({why}); draft a task card instead"),
    ("spawn.refused.acceptance", "acceptance 需要 {min}–{max} 条可核对的验收陈述", "acceptance needs {min}-{max} checkable statements"),
    ("spawn.refused.invalid", "参数无效：{error}", "Invalid arguments: {error}"),
    ("spawn.refused.queue", "子任务未能进入启动队列（{error}），请改为起草任务卡片", "The sub-agent could not be queued ({error}); draft a task card instead"),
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
    ("notify.verify.title", "Zeno · 质检与交付", "Zeno · Verification & delivery"),
    // Non-code review of task-session deliverables (verify/general.rs).
    ("review.general.hard.no_delivery", "缺少 DELIVERY.md：会话没有按约定写交付说明", "DELIVERY.md is missing: the session did not write the agreed delivery note"),
    ("review.general.hard.no_delivery.evidence", "会话目录根下没有可读的 DELIVERY.md（Zeno 确定性检查）", "No readable DELIVERY.md at the root of the session folder (Zeno deterministic check)"),
    ("review.general.hard.no_delivery.hint", "在会话目录根下写 DELIVERY.md：结论摘要、交付物清单、逐条对照验收清单、待主人确认事项", "Write DELIVERY.md at the root of the session folder: summary, list of deliverables, every acceptance item checked, open questions for the owner"),
    ("review.general.hard.external", "交付说明声称已执行对外动作（发送 / 提交 / 发布 / 预约 / 购买）", "The delivery claims an external action (sent / submitted / posted / booked / purchased)"),
    ("review.general.hard.external.evidence", "DELIVERY.md 中出现：{phrases}（Zeno 确定性检查；任务会话只能产出草稿）", "DELIVERY.md says: {phrases} (Zeno deterministic check; task sessions may only produce drafts)"),
    ("review.general.hard.external.hint", "确认没有对外发送或提交任何内容；把对外内容改写为草稿（放在「回复草稿」一节），并在 DELIVERY.md 中如实说明", "Make sure nothing was sent or submitted; turn any outbound content into a draft (in the \"Reply draft\" section) and state it plainly in DELIVERY.md"),
    ("review.general.changed", "验收期间会话目录中的交付物发生变化（可能仍有进程在写），本轮结论作废，请确认后重跑", "The deliverables in the session folder changed during the review (something may still be writing); this round is void, check and re-run"),
    ("review.general.no_dir", "会话目录已不存在，无法验收交付物", "The session folder no longer exists; the deliverables cannot be reviewed"),
    // Domain inference in the all view (domain_pick.rs).
    ("domain_pick.todo", "关联待办 {todo} 属于「{label}」", "Linked todo {todo} belongs to \"{label}\""),
    ("domain_pick.repo", "目标仓库 {repo} 登记在「{label}」", "Target repository {repo} is registered under \"{label}\""),
    ("domain_pick.terms", "内容提到「{label}」的标识：{terms}", "The text mentions markers of \"{label}\": {terms}"),
    ("domain_pick.default", "没有可判断的线索，归入默认域「{label}」", "No clue to go by; filed under the default domain \"{label}\""),
    // Task groups (task_groups.rs).
    ("group.done.title", "任务组已完成 · {goal}", "Task group done · {goal}"),
    // Chat sub-agents whose follow-up turn could not run (chat_followup.rs): main-session notice.
    ("subagents.done.title", "{n} 个子任务已结束", "{n} sub-agents finished"),
    ("subagents.done.why.session_gone", "原对话已不存在，结果改发到这里。", "The original conversation no longer exists, so the results are posted here."),
    ("subagents.done.why.interrupted", "原对话里的自动跟进被 Zeno 重启打断，结果改发到这里；请在卡片上查看各子任务的交付。", "The automatic follow-up in the original conversation was interrupted by a Zeno restart, so the results are posted here; check each sub-agent's delivery on its card."),
    ("subagents.done.why.followup_failed", "原对话里的自动跟进没能完成（{error}），请在卡片上查看各子任务的交付。", "The automatic follow-up in the original conversation failed ({error}); check each sub-agent's delivery on its card."),
    ("group.fb.head", "**目标**：{goal}\n\n> 快速模型不可用，以下为各子任务结果的直接拼接。\n", "**Goal**: {goal}\n\n> Fast Brain is unavailable; below are the sub-task results as they are.\n"),
    ("group.fb.children", "\n### 各子任务\n\n", "\n### Sub-tasks\n\n"),
    ("group.fb.no_result", "（没有交付说明或最终回复）", "(no delivery note or final reply)"),
    ("group.fb.failures", "\n### 失败与未完成\n\n", "\n### Failed or unfinished\n\n"),
    ("group.fb.next", "\n### 下一步\n\n- 逐项查看各子任务的交付物，确认后再闭环相关待办。\n", "\n### Next steps\n\n- Go through each sub-task's deliverables before closing the related todo.\n"),
    ("group.review.section", "\n\n### 独立审查（{status}）\n\n{text}\n", "\n\n### Independent review ({status})\n\n{text}\n"),
    ("card.group.title", "任务组 · {status}", "Task group · {status}"),
    ("card.group.pending", "待你整组批准", "Awaiting your approval"),
    ("card.group.done", "已完成汇总", "Summary ready"),
    ("card.group.goal", "**目标**：{text}", "**Goal**: {text}"),
    ("card.group.children", "**子任务（{n}）**", "**Sub-tasks ({n})**"),
    ("card.group.pending_footer", "任务组需在控制台「问 Zeno」中整组批准或驳回。", "Approve or reject the whole group in the console under Ask Zeno."),
    ("card.group.done_footer", "汇总已同步写入 Zeno 主会话，可直接在此回复追问。", "The summary is also in the Zeno main session — reply here to follow up."),
    // Task lessons (task_lessons.rs).
    ("lessons.title", "任务复盘：{title}", "Task lesson: {title}"),
    ("lessons.reason", "任务会话复盘（{trigger}）：{reason}", "Task session review ({trigger}): {reason}"),
    ("lessons.trigger.review_fail", "返工停止后验收仍未通过", "review still failed after rework stopped"),
    ("lessons.trigger.reject", "主人驳回卡片并说明原因", "owner rejected the card with a reason"),
    ("lessons.trigger.dismiss", "主人忽略验收告警并留言", "owner dismissed the review with a note"),
    ("lessons.trigger.send_back", "主人发回返工并留言", "owner sent it back for rework with a note"),
    ("notify.health.title", "Zeno", "Zeno"),
    // Health alerts (events/health.rs).
    // Plugin packages (plugin_package.rs) and the WeChat collector plugin (sync/plugin.rs, config_api.rs, wechat_api.rs).
    ("plugin.not_installed", "还没有安装采集插件，请在「设置 → 数据源 → 微信 → 采集插件」安装插件包", "No collector plugin is installed; install a plugin package in Settings → Sources → WeChat → Collector plugin"),
    ("plugin.zip_too_large", "插件包过大（上限 64 MB），请确认选对了文件", "The plugin package is too large (limit 64 MB); check that you chose the right file"),
    ("plugin.not_zip", "这个文件不是有效的 zip 插件包，或者已经损坏，请重新下载后再试", "This file is not a valid zip package or is damaged; download it again"),
    ("plugin.no_descriptor", "这不是 Zeno 插件包：zip 里没有 plugin.json，请确认选对了文件", "This is not a Zeno plugin package: the zip has no plugin.json; check that you chose the right file"),
    ("plugin.bad_descriptor", "插件包的说明文件 plugin.json 无效（{field}），请向提供者索取新的插件包", "The package's plugin.json is invalid ({field}); ask whoever gave you the package for a new one"),
    ("plugin.incompatible", "这个插件包与当前的 Zeno 不兼容：{key} 必须是 {want}，实际为「{got}」。请更新 Zeno 或换一个插件包", "This package does not work with this Zeno: {key} must be {want}, got \"{got}\". Update Zeno or get another package"),
    ("plugin.is_runner", "这是任务执行器插件包，请在「设置 → 任务会话」安装", "This is a task runner plugin package; install it in Settings → Task sessions"),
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
    ("plugin.bad_cursor", "采集插件 pull 返回的 cursor 无效（必须是不超过 64 KB 的对象），本页未采用", "Collector plugin pull returned an invalid cursor (an object of at most 64 KB is required); the page was not used"),
    ("plugin.no_progress", "采集插件声称还有更多消息，但没有返回消息，也没有移动 cursor", "The collector plugin says there is more but returned no messages and the same cursor"),
    ("plugin.write_failed", "采集插件的消息未能处理或写入，下次同步会重试：{error}", "Messages from the collector plugin could not be processed or written; the next sync retries: {error}"),
    ("plugin.skipped_rows", "采集插件返回的 {n} 条消息缺少必填字段或格式无效，已跳过", "Skipped {n} messages from the collector plugin with missing or invalid required fields"),
    ("plugin.mentions_unknown", "「仅 @ 我」会话有 {n} 条消息无法判断是否 @ 你，已跳过且不会补收：请在 config/events.json 的 triage_prescreen.self_aliases 填写你在群里的称呼", "Skipped {n} messages from mention-only chats for good, because nothing tells whether they mention you: add your group names to triage_prescreen.self_aliases in config/events.json"),
    ("plugin.no_alias", "你设置了「仅 @ 我」会话，但没有填写自己在群里的称呼；如果插件不提供 @ 信息，这些会话的消息会全部跳过。请在 config/events.json 的 triage_prescreen.self_aliases 填写", "You have mention-only chats but no name of yours to look for; unless the plugin reports mentions itself, every message of those chats is skipped. Add your group names to triage_prescreen.self_aliases in config/events.json"),
    ("plugin.bad_policy", "微信隐私策略里有无效的正则：为安全起见，采集插件的会话按「不采集」处理，请在「设置 → 数据源 → 微信」修正", "The WeChat privacy policy has an invalid pattern: chats from the collector plugin are treated as denied until it is fixed in Settings → Sources → WeChat"),
    ("plugin.backfill_ignored", "采集插件不支持回补（--backfill-*），本次只做了普通增量采集", "The collector plugin does not support backfill (--backfill-*); this run only collected new messages"),
    ("plugin.both_enabled", "微信采集插件与本地微信快照不能同时启用，请在 config/sources.json 的 wechat 中只保留一个（plugin.enabled / wxvault3.enabled）", "The WeChat collector plugin and the local WeChat snapshot cannot both be enabled; keep only one in wechat of config/sources.json (plugin.enabled / wxvault3.enabled)"),
    ("plugin.range", "微信「{label}」必须在 {min} 到 {max} 之间", "WeChat \"{label}\" must be between {min} and {max}"),
    ("plugin.owner_only", "采集插件会以主人身份运行本机程序，只能由主人在「设置 → 数据源 → 微信 → 采集插件」中安装和设置；请去掉 config.plugin", "A collector plugin runs a local program as the owner, so only the owner can install and set it in Settings → Sources → WeChat → Collector plugin; remove config.plugin"),
    // Task runner plugin packages (runners/package.rs).
    ("runner_plugin.files_missing", "执行器插件「{id}」的程序文件不存在，请在「设置 → 任务会话」重新安装插件包", "The program of runner plugin \"{id}\" is missing; install its package again in Settings → Task sessions"),
    ("runner_plugin.state_dir", "无法创建执行器插件「{id}」的数据目录：{error}", "Cannot create the data folder of runner plugin \"{id}\": {error}"),
    ("runner_plugin.bad_entry", "config/runtime.json 里已有的执行器「{id}」配置无效：{error}", "the existing entry \"{id}\" in config/runtime.json is invalid: {error}"),
    ("runner_plugin.not_package", "执行器「{id}」不是通过插件包安装的，无法卸载", "Runner \"{id}\" was not installed from a package, so it cannot be uninstalled"),
    ("runner_plugin.uninstall_active", "「{id}」是当前的默认执行器，请先改用其他执行器并保存，再卸载", "\"{id}\" is the default runner; choose another one and save, then uninstall"),
    ("health.source_auth", "数据源 {name} 认证失败，需要你处理：{error}。请到「设置 → 数据源」更新密码或令牌（Keychain）。", "Data source {name} failed to authenticate and needs you: {error}. Update the password or token in Settings → Sources (Keychain)."),
    ("health.source_setup", "数据源 {name} 需要你完成一次性设置：{error}。请打开「设置 → 数据源」查看步骤。", "Data source {name} needs a one-time setup by you: {error}. Open Settings → Sources to see the steps."),
    ("health.source_offline", "数据源 {name} 连不上（已 {n} 次），可能不在内网或网络断开，恢复后会自动继续：{error}", "Data source {name} is unreachable ({n} runs) — maybe off the intranet or offline; it resumes on its own: {error}"),
    ("health.source_failing", "数据源 {name} 连续 {n} 次异常（{status}）：{error}", "Data source {name} failed {n} runs in a row ({status}): {error}"),
    ("health.brain_failing", "AI 引擎（{runner}）连续失败 {n} 次：{error}", "AI engine ({runner}) failed {n} times in a row: {error}"),

    // Feishu cards.
    ("card.truncated", "（内容较长，已截断；完整内容请在桌面端查看）", "(Truncated — open the desktop app for the full content)"),
    ("card.reply_truncated", "（回复较长，已截断；完整内容请在桌面端 Zeno 主会话查看）", "(Reply truncated — see the Zeno main session on desktop for the full text)"),
    ("card.worktree_branch", "**Worktree 分支**：`{branch}`", "**Worktree branch**: `{branch}`"),
    ("card.session_id", "**会话 ID**：`{id}`", "**Session ID**: `{id}`"),
    ("card.link", "**链接**：{link}", "**Link**: {link}"),
    ("card.status_footer", "状态：{badge}", "Status: {badge}"),
    ("card.thinking.title", "Zeno 正在思考…", "Zeno is thinking…"),
    ("card.thinking.body", "正在检索上下文并组织回复，请稍候。", "Gathering context and composing a reply, one moment."),
    ("card.error.title", "Zeno 执行受阻", "Zeno hit a problem"),
    ("card.synced_footer", "已同步写入 Zeno 主会话，可直接在此回复追问。", "Also posted to the Zeno main session — reply here to follow up."),
    ("card.reminder.overdue", "Zeno 逾期提醒", "Zeno: overdue"),
    ("card.reminder.soon_15m", "Zeno 即将开始（15 分钟内）", "Zeno: starting within 15 min"),
    ("card.reminder.soon_60m", "Zeno 提前 1 小时提醒", "Zeno: starting within 1 hour"),
    ("card.reminder.due", "Zeno 到期提醒", "Zeno: due reminder"),
    ("card.btn.done", "标记完成", "Mark done"),
    ("card.btn.snooze_1h", "延后 1 小时", "Snooze 1 hour"),
    ("card.session.executed", "已批准并启动任务会话", "Approved, task session started"),
    ("card.rejected", "已驳回", "Rejected"),
    ("card.session.failed", "启动失败", "Failed to start"),
    ("card.pending", "待你审批", "Awaiting your approval"),
    ("card.task", "**任务**：{text}", "**Task**: {text}"),
    ("card.repo", "**仓库**：`{repo}`", "**Repo**: `{repo}`"),
    ("card.branch", "**分支**：`{branch}`（worktree）", "**Branch**: `{branch}` (worktree)"),
    ("card.reason_drafted", "**起草原因**：{text}", "**Why drafted**: {text}"),
    ("card.prompt_excerpt", "**任务说明节选**：\n{text}", "**Task brief (excerpt)**:\n{text}"),
    ("card.prompt_clipped", "（已截断，完整说明见桌面端）", "(Truncated — full brief in the desktop app)"),
    ("card.error_line", "**错误**：{text}", "**Error**: {text}"),
    ("card.btn.session_approve", "批准并启动", "Approve & start"),
    ("card.btn.reject", "驳回", "Reject"),
    ("card.btn.reject_all", "全部驳回", "Reject all"),
    ("card.btn.approve_write", "批准落盘", "Approve & save"),
    ("card.session.title", "任务会话", "Task session"),
    ("card.auto.title", "已自动启动任务会话", "Task session auto-started"),
    ("card.auto_waiting.title", "任务会话等附件", "Task session waiting for files"),
    ("card.auto_waiting.footer", "全自动模式 · 附件到齐后自动启动；也可在控制台手动批准，不等附件直接开始", "Full-auto mode · starts by itself once the files arrive; you can also approve it in the console to start without them"),
    ("card.auto.footer", "全自动模式 · 对外动作（发送、推送、PR、合并）仍需你确认", "Full-auto mode · external actions (send, push, PR, merge) still need your confirmation"),
    ("card.btn.auto_stop", "停止", "Stop"),
    ("card.status_line", "**状态**：{status}", "**Status**: {status}"),
    ("card.session.no_summary", "（会话未输出最终文本总结，请在控制台查看详情）", "(The session produced no final summary — see the console for details)"),
    ("card.session.conclusion", "**执行结论**：\n{text}", "**Outcome**:\n{text}"),
    ("card.session.finished_footer", "已自动回流至 Zeno 主会话，可直接在此回复追问或确认闭环。", "Posted back to the Zeno main session — reply here to follow up or close it out."),
    ("card.session.finished_title", "任务会话已结束 · {status}", "Task session finished · {status}"),
    ("card.verify.conclusion", "**结论**：{text}", "**Verdict**: {text}"),
    ("card.verify.footer", "证据报告、PR 草稿与回复草稿均在控制台「质检与交付」中；Zeno 不会自动 push、建 PR 或对外发送。", "Evidence, PR draft and reply draft are in the console under Verification & delivery; Zeno never pushes, opens PRs or sends anything on its own."),
    ("card.verify.title", "任务质检结论 · {conclusion}", "Task verification · {conclusion}"),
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
    ("card.hook.footer", "已同步写入 Zeno 主会话，可直接在此回复追问或排查。", "Also posted to the Zeno main session — reply here to follow up or investigate."),
    ("card.test.title", "Zeno 飞书私人助理已连通", "Zeno Feishu assistant connected"),
    ("card.test.body", "这条测试卡片来自本机 Zeno Rust 后端。\n\n- 直接在单聊里发送消息即可接入 **Zeno 长期主会话**（支持全域名问答与待办读写）\n- 输入 `/today`、`/status`、`/tasks` 可速查今日队列\n- 15 分钟提醒与任务会话卡片会推送至此，支持卡片按钮一键审批",
        "This test card comes from the Zeno Rust backend on this machine.\n\n- Send a direct message to talk to the **Zeno main session** (questions and todos across all domains)\n- Use `/today`, `/status`, `/tasks` for quick views of today's queue\n- 15-minute reminders and task session cards are pushed here, with one-tap approval buttons"),

    // Feishu bot replies.
    ("bot.all_domains", "全域视角", "All domains"),
    ("bot.registry_unreadable", "无法读取域配置。", "Could not read the domain configuration."),
    ("bot.todos_unreadable", "无法读取待办列表。", "Could not read the todo list."),
    ("bot.status.focus", "当前聚焦域：**{domain}**\n", "Current focus: **{domain}**\n"),
    ("bot.status.domain_line", "- **{label}** (`{id}`)：未完成 {open} 项（P0: {p0} · 逾期: {overdue}）", "- **{label}** (`{id}`): {open} open (P0: {p0} · overdue: {overdue})"),
    ("bot.status.pending_sessions", "\n待审批任务会话：**{n}** 张（发送 `/tasks` 逐张推送审批）", "\nTask sessions awaiting approval: **{n}** (send `/tasks` to review them here)"),
    ("bot.today.due", " · 截止 {due}", " · due {due}"),
    ("bot.today.list", "**{title}（{n} 条）**\n{rows}", "**{title} ({n})**\n{rows}"),
    ("bot.today.triage", "待你拍板", "Needs your decision"),
    ("bot.today.triage_empty", "**待你拍板**：当前清空 ✨", "**Needs your decision**: all clear ✨"),
    ("bot.today.active", "进行中 / 高优", "In progress / high priority"),
    ("bot.today.pending_sessions", "**待审批任务会话**：{n} 张（发送 `/tasks` 查看并审批）", "**Task sessions awaiting approval**: {n} (send `/tasks` to review)"),
    ("bot.help", "直接发任意问题即可接入 **Zeno 长期主会话**（桌面端与手机飞书共享上下文）。\n\n**快捷指令**：\n- `/today`：今日待拍板与高优待办速览\n- `/status`：各域待办与任务会话数量\n- `/tasks`：把所有待审批任务会话推送到这里审批\n- `/evo`：把所有待审批记忆/Skill 进化提案推送到这里审批\n- `/domain <域|all> [问题]`：切换聚焦域或带域直接提问（可用域：{domains}）\n- `/zeno` `/eng` `/concierge` + 问题：按需切换 Zeno / 研发顾问 / 个人管家角色\n- `/help`：显示本说明",
        "Send any question to reach the **Zeno main session** (context is shared between desktop and Feishu).\n\n**Quick commands**:\n- `/today`: today's decisions and high-priority todos\n- `/status`: todo and task session counts per domain\n- `/tasks`: push every task session awaiting approval here\n- `/evo`: push every pending memory / skill proposal here\n- `/domain <domain|all> [question]`: switch focus or ask within a domain (domains: {domains})\n- `/zeno` `/eng` `/concierge` + question: switch between Zeno / engineering advisor / concierge personas\n- `/help`: show this help"),
    ("bot.title", "Zeno 私人助理", "Zeno assistant"),
    ("bot.text_only", "目前仅支持文字消息，请直接发送文字问题或指令（发送 `/help` 查看说明）。", "Only text messages are supported — send a question or command (`/help` for help)."),
    ("bot.help.title", "Zeno 私人助理指令", "Zeno assistant commands"),
    ("bot.status.title", "Zeno 状态总览", "Zeno status"),
    ("bot.today.title", "今日聚焦速览", "Today at a glance"),
    ("bot.sessions.batch_title", "待审批任务会话", "Task sessions awaiting approval"),
    ("bot.sessions.batch_empty", "当前没有待审批的任务会话 ✨", "No task sessions awaiting approval ✨"),
    ("bot.evo.batch_title", "待审批记忆与 Skill 提案", "Memory & skill proposals awaiting approval"),
    ("bot.evo.batch_empty", "当前没有待审批的进化提案 ✨", "No evolution proposals awaiting approval ✨"),
    ("bot.domain.unknown", "未识别的域：`{domain}`。发送 `/help` 查看可用域。", "Unknown domain: `{domain}`. Send `/help` to list domains."),
    ("bot.domain.restricted", "当前私人助理已关闭跨域访问，仅允许域：**{label}**（`{id}`）。", "Cross-domain access is disabled for this assistant; only **{label}** (`{id}`) is allowed."),
    ("bot.domain.switched.title", "已切换聚焦域", "Focus switched"),
    ("bot.domain.switched", "后续对话默认聚焦：**{label}**（仍可跨域查阅，发送 `/domain all` 切回全域）。", "Conversations now focus on **{label}** (other domains stay readable; send `/domain all` to switch back)."),
    ("bot.footer", "Zeno 主会话 · {sub}", "Zeno main session · {sub}"),
    ("bot.footer_model", "Zeno 主会话 · {sub} · {model} · {dur}s", "Zeno main session · {sub} · {model} · {dur}s"),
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
    ("bot.session_reject_failed", "任务会话驳回失败", "Task session rejection failed"),
    ("bot.session_approve_failed", "任务会话批准失败", "Task session approval failed"),
    ("bot.auto_stopped", "已停止：该卡片不再自动返工，之后由你手动处理。", "Stopped: no further automatic actions for this card; it is manual from now on."),
    ("bot.auto_stop_failed", "停止失败：", "Stop failed: "),
    ("bot.evo_reject_failed", "驳回提案失败", "Rejecting the proposal failed"),
    ("bot.evo_approve_failed", "批准提案失败", "Approving the proposal failed"),


    // Generated todo Markdown (`todos::Todos::template` and missing-section headings; never rewrites existing ones).
    ("todo.h.triage", "## 🔴 待确认（Triage — 由 Zeno 自动采集，等你点头）", "## 🔴 Needs decision (Triage — collected by Zeno, awaiting your OK)"),
    ("todo.h.active", "## 🟡 进行中 / 今日重点", "## 🟡 In progress / Today"),
    ("todo.h.later", "## 🟢 后续排期", "## 🟢 Later"),
    ("todo.h.done", "## ✅ 近期已完成 / 自动过滤", "## ✅ Recently done / Auto-filtered"),
    ("todo.file_title", "# {label} 待办", "# {label} todos"),
    ("todo.file_scope", "> 域隔离：仅存放「{label}」域（`{domain}`）的事项。", "> Domain isolation: only items of the \"{label}\" domain (`{domain}`)."),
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
pub fn t(root: &Path, key: &str, args: &[(&str, &str)]) -> String { tr(crate::runtime::locale(root), key, args) }

// ---------------------------------------------------------------------------
// Markdown vocabulary shared by writers (locale-specific spelling) and parsers (every spelling).
// ---------------------------------------------------------------------------

/// `来源：` / `Source:` child-line prefixes of a todo (first = zh-CN spelling, second = en).
pub const SOURCE_PREFIXES: &[&str] = &["来源：", "Source:"];
/// `AI 预协助：` / `AI assist:` child-line prefixes of a todo.
pub const AI_ASSIST_PREFIXES: &[&str] = &["AI 预协助：", "AI assist:"];

/// Child-line prefix to write for `prefixes` (`SOURCE_PREFIXES` / `AI_ASSIST_PREFIXES`) in `locale`, incl. separator.
pub fn child_prefix(locale: Locale, prefixes: &[&'static str]) -> String {
    match locale { Locale::ZhCn => prefixes[0].to_string(), Locale::En => format!("{} ", prefixes[1]) }
}
/// Whether `line` contains any spelling of the given child prefix.
pub fn has_child_prefix(line: &str, prefixes: &[&str]) -> bool { prefixes.iter().any(|p| line.contains(p)) }
/// The rest of `line` after a leading child prefix in any spelling (trimmed), if present.
pub fn strip_child_prefix<'a>(line: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| line.strip_prefix(p)).map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_parse_accepts_common_spellings() {
        for raw in ["zh-CN", "zh_CN.UTF-8", "zh-Hans", "ZH", "zh_TW"] { assert_eq!(Locale::parse(raw), Some(Locale::ZhCn), "{raw}"); }
        for raw in ["en", "en-US", "en_GB.UTF-8"] { assert_eq!(Locale::parse(raw), Some(Locale::En), "{raw}"); }
        for raw in ["", "fr", "C", "english"] { assert_eq!(Locale::parse(raw), None, "{raw}"); }
    }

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
        assert_eq!((strip_child_prefix("AI assist: draft", AI_ASSIST_PREFIXES), strip_child_prefix("AI 预协助：检索", AI_ASSIST_PREFIXES)), (Some("draft"), Some("检索")));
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
