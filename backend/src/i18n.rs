//! zh-CN / en catalog for user-visible backend text (API errors, desktop notifications, Feishu cards) and the
//! fixed vocabulary of generated brief / todo Markdown. The effective locale per data root comes from
//! [`crate::runtime::locale`]. LLM prompts live in [`crate::prompts`]; model-written content is never translated.
//!
//! Markdown is written in the root's locale but every parser accepts all spellings (see the alias helpers at
//! the end), so years of existing zh-CN briefs / todos and files written after a locale switch keep working.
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
    ("err.invalid_locale", "locale 无效：{value}（可选 zh-CN / en）", "Invalid locale: {value} (expected zh-CN or en)"),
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
    ("err.schedules_object", "schedules 必须是 JSON 对象", "schedules must be a JSON object"),
    ("err.reminder_interval", "reminders.interval_minutes 必须在 1 到 10 之间", "reminders.interval_minutes must be between 1 and 10"),
    ("err.events_config_malformed", "config/events.json 不是有效的 JSON 对象，已拒绝覆盖，请先手动修复（{error}）", "config/events.json is not a valid JSON object; refusing to overwrite it — fix the file by hand first ({error})"),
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
    ("err.coding_loop_effort", "验收强度无效：{value}（可选 low / medium / high）", "Invalid review effort: {value} (expected low, medium or high)"),
    ("err.coding_loop_model_unknown", "{key}：当前任务执行器没有可用的模型 {provider} / {model}，请在执行器中启用后再选择", "{key}: the active runner does not list the model {provider} / {model}; enable it in the runner first"),
    ("err.coding_loop_repo_path", "仓库路径必须是绝对路径：{path}", "Repository path must be absolute: {path}"),
    ("err.schedule_no_days", "{key}: 启用时至少选择一个星期日", "{key}: pick at least one weekday when enabled"),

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
    ("notify.rhythm.title", "Zeno 幕僚简报", "Zeno briefing"),
    ("notify.rhythm.morning", "Zeno 晨报", "Zeno morning brief"),
    ("notify.rhythm.morning.sub", "今日聚焦与日程已生成", "Today's focus and schedule are ready"),
    ("notify.rhythm.evening", "Zeno 晚间复盘", "Zeno evening wrap-up"),
    ("notify.rhythm.evening.sub", "承诺核对与复盘已更新", "Commitments check and wrap-up updated"),
    ("notify.rhythm.weekly", "Zeno 周报", "Zeno weekly review"),
    ("notify.rhythm.weekly.sub", "本周复盘已写入简报", "This week's review was added to the brief"),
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
    ("review.general.unchecked", "（验收员未逐条核对此项）", "(the reviewer did not check this item)"),
    ("review.general.unchecked_gap", "验收员有 {n} 条验收项未逐条核对", "The reviewer did not check {n} acceptance item(s) one by one"),
    ("review.general.missing_item", "验收项未满足：{item}", "Acceptance item not met: {item}"),
    ("review.general.missing_item.hint", "补齐该项并在 DELIVERY.md 中写明依据", "Complete this item and state the evidence in DELIVERY.md"),
    ("review.general.reviewer_failed", "独立审查未完成（{error}），本轮结论只依据 Zeno 确定性检查", "The independent review did not complete ({error}); this round relies on Zeno's deterministic checks only"),
    ("review.general.changed", "验收期间会话目录中的交付物发生变化（可能仍有进程在写），本轮结论作废，请确认后重跑", "The deliverables in the session folder changed during the review (something may still be writing); this round is void, check and re-run"),
    ("review.general.no_dir", "会话目录已不存在，无法验收交付物", "The session folder no longer exists; the deliverables cannot be reviewed"),
    // Domain inference in the all view (domain_pick.rs).
    ("domain_pick.todo", "关联待办 {todo} 属于「{label}」", "Linked todo {todo} belongs to \"{label}\""),
    ("domain_pick.repo", "目标仓库 {repo} 登记在「{label}」", "Target repository {repo} is registered under \"{label}\""),
    ("domain_pick.terms", "内容提到「{label}」的标识：{terms}", "The text mentions markers of \"{label}\": {terms}"),
    ("domain_pick.default", "没有可判断的线索，归入默认域「{label}」", "No clue to go by; filed under the default domain \"{label}\""),
    // Task groups (task_groups.rs).
    ("group.done.title", "任务组已完成 · {goal}", "Task group done · {goal}"),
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
    ("health.source_auth", "数据源 {name} 认证失败，需要你处理：{error}。请到「设置 → 域与数据源」更新密码或令牌（Keychain）。", "Data source {name} failed to authenticate and needs you: {error}. Update the password or token in Settings → Domains & sources (Keychain)."),
    ("health.source_offline", "数据源 {name} 连不上（已 {n} 次），可能不在内网或网络断开，恢复后会自动继续：{error}", "Data source {name} is unreachable ({n} runs) — maybe off the intranet or offline; it resumes on its own: {error}"),
    ("health.source_failing", "数据源 {name} 连续 {n} 次异常（{status}）：{error}", "Data source {name} failed {n} runs in a row ({status}): {error}"),
    ("health.brain_failing", "AI 引擎（{runner}）连续失败 {n} 次：{error}", "AI engine ({runner}) failed {n} times in a row: {error}"),
    ("health.brief_missing", "今日简报 {path} 尚未生成", "Today's brief {path} has not been generated yet"),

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
    ("card.rhythm.morning", "晨报 · 每日聚焦", "Morning brief · Today's focus"),
    ("card.rhythm.evening", "晚间复盘 · 承诺核对", "Evening wrap-up · Commitments"),
    ("card.rhythm.weekly", "周报 · 本周复盘", "Weekly review"),
    ("card.rhythm.other", "Zeno 幕僚动态", "Zeno updates"),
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
    ("card.test.body", "这条测试卡片来自本机 Zeno Rust 后端。\n\n- 直接在单聊里发送消息即可接入 **Zeno 长期主会话**（支持全域名问答与待办读写）\n- 输入 `/today`、`/status`、`/tasks` 可零 Token 速查今日队列\n- 晨报、15 分钟提醒与任务会话卡片会推送至此，支持卡片按钮一键审批",
        "This test card comes from the Zeno Rust backend on this machine.\n\n- Send a direct message to talk to the **Zeno main session** (questions and todos across all domains)\n- Use `/today`, `/status`, `/tasks` for zero-token quick views of today's queue\n- Morning briefs, 15-minute reminders and task session cards are pushed here, with one-tap approval buttons"),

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
    ("bot.help", "直接发任意问题即可接入 **Zeno 长期主会话**（桌面端与手机飞书共享上下文）。\n\n**零 Token 快捷指令**：\n- `/today`：今日待拍板与高优待办速览\n- `/status`：各域待办与任务会话数量\n- `/tasks`：把所有待审批任务会话推送到这里审批\n- `/evo`：把所有待审批记忆/Skill 进化提案推送到这里审批\n- `/domain <域|all> [问题]`：切换聚焦域或带域直接提问（可用域：{domains}）\n- `/zeno` `/eng` `/concierge` + 问题：按需切换 Zeno / 研发顾问 / 个人管家角色\n- `/help`：显示本说明",
        "Send any question to reach the **Zeno main session** (context is shared between desktop and Feishu).\n\n**Zero-token commands**:\n- `/today`: today's decisions and high-priority todos\n- `/status`: todo and task session counts per domain\n- `/tasks`: push every task session awaiting approval here\n- `/evo`: push every pending memory / skill proposal here\n- `/domain <domain|all> [question]`: switch focus or ask within a domain (domains: {domains})\n- `/zeno` `/eng` `/concierge` + question: switch between Zeno / engineering advisor / concierge personas\n- `/help`: show this help"),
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

    // Generated brief Markdown (`brief_schema::render_markdown`). zh-CN must stay byte-identical to the
    // pre-i18n output: the legacy parser and existing sidecar hashes depend on it.
    ("brief.title.daily", "Zeno 每日简报 — {date}", "Zeno daily brief — {date}"),
    ("brief.title.weekly", "Zeno 每周复盘 — {date}", "Zeno weekly review — {date}"),
    ("brief.meta.generated", "> 生成时间：{text}", "> Generated: {text}"),
    ("brief.meta.headline", "> 今日定调：{text}", "> Headline: {text}"),
    ("brief.meta.sources", "> 数据源状态：{text}", "> Sources: {text}"),
    ("brief.src.ok", "● 正常", "● OK"),
    ("brief.src.warn", "◐ 注意", "◐ Warning"),
    ("brief.src.error", "✕ 异常", "✕ Error"),
    ("brief.h.takeaways", "核心判断", "Key takeaways"),
    ("brief.h.focus", "今日 Top 3 聚焦", "Today's top 3"),
    ("brief.h.triage", "【待确认】（按紧急度与风险排序）", "Needs decision (by urgency and risk)"),
    ("brief.h.fyi", "团队与业务知情（FYI）", "Team & business FYI"),
    ("brief.h.radar", "风险与等待雷达", "Risk & waiting radar"),
    ("brief.h.horizon", "近期时间轴", "Upcoming timeline"),
    ("brief.h.engineering", "工程与代码脉搏", "Engineering pulse"),
    ("brief.h.ai_ready", "AI 可立即接手", "AI can take over now"),
    ("brief.h.domain", "{label}重点", "{label} highlights"),
    ("brief.h.domain_ascii", "{label} 重点", "{label} highlights"),
    ("brief.triage_empty", "- 暂无待拍板事项。", "- Nothing awaiting your decision."),
    ("brief.field", "   - **{label}**：{text}", "   - **{label}**: {text}"),
    ("brief.f.background", "背景", "Context"),
    ("brief.f.source", "来源", "Source"),
    ("brief.f.suggestion", "建议", "Suggestion"),
    ("brief.f.ai_preexec", "AI 可预执行", "AI can pre-run"),
    ("brief.tag.general", "综合", "General"),
    ("brief.badge.waiting_other", "球在对方侧", "Ball in their court"),
    ("brief.badge.overdue", "已逾期", "Overdue"),
    ("brief.badge.system", "系统异常", "System issue"),
    ("brief.badge.stalled", "跨日未闭环", "Open across days"),
    ("brief.kind.new", "新增待办", "New todo"),
    ("brief.kind.progress", "进展更新", "Progress"),
    ("brief.kind.closed", "已闭环", "Closed"),
    ("brief.kind.risk", "风险提醒", "Risk"),
    ("brief.kind.open", "既有待办", "Open todo"),
    ("brief.kind.info", "动态", "Update"),
    ("brief.situation", "- **态势**：{text}", "- **Status**: {text}"),
    ("brief.highlight", "- **{kind}**：{text}", "- **{kind}**: {text}"),
    ("brief.filtered", "- **已自动过滤（{n} 条）**：{text}", "- **Auto-filtered ({n})**: {text}"),
    ("brief.n_msgs", " {n} 条", " ×{n}"),
    ("brief.list_sep", "、", ", "),
    ("brief.paren", "（{text}）", " ({text})"),
    ("brief.domain_clear", "无新增动态，当前待办清零", "No new activity; todos are clear"),
    ("brief.domain_filtered", "无新增待办，已自动过滤 {n} 条噪音", "No new todos; {n} noise messages filtered"),
    ("brief.fyi_outcome", "业务动态", "Business update"),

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

/// Heading fragments marking a brief's needs-decision (【待确认】) section; matched case-insensitively as substrings.
pub const NEEDS_DECISION_ALIASES: &[&str] = &["待确认", "needs decision", "needs your decision", "pending decision", "awaiting decision"];

/// Whether a `## ` heading (without the hashes) is a brief's needs-decision section in any language.
pub fn is_needs_decision_heading(heading: &str) -> bool {
    let h = heading.to_lowercase();
    NEEDS_DECISION_ALIASES.iter().any(|a| h.contains(a))
}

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

/// Picks the zh-CN (`[0]`) or en (`[1]`) spelling from a two-element alias list.
pub fn pick_alias(locale: Locale, aliases: &[&'static str; 2]) -> &'static str { match locale { Locale::ZhCn => aliases[0], Locale::En => aliases[1] } }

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
        for h in ["【待确认】（按紧急度与风险排序）", "Needs decision (by urgency and risk)", "needs your decision"] { assert!(is_needs_decision_heading(h), "{h}"); }
        assert!(!is_needs_decision_heading("个人重点") && !is_needs_decision_heading("Personal highlights"));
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
