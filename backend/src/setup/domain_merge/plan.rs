//! What a merge would do: the frozen context, the prechecks, the dry run over the steps, and the references a deletion asks for.
use super::{
    Ctx, Journal, MResult, MergeArgs, MergeError, MergePlan, PROBE_TARGET, Rekey, Run, STATE_DIRS, STEPS, TagChoice,
    backups_root, count_reference_scan, ext, files_under, find_journal, json_files, norm, rel_of, sessions, tr,
};
use crate::{
    base::{config::Domains, i18n::Locale, rules, sources::{self, Connection}, util::{self, Lock, s}},
    data::{records::scope::Scope, scheduled_tasks, todos},
    knowledge::memory,
};
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashSet}, fs, path::{Path, PathBuf}};

// ---------------------------------------------------------------------------------------------------------------
// Plan / precheck
// ---------------------------------------------------------------------------------------------------------------

fn spellings_of(reg: &Domains, id: &str) -> (Vec<String>, Vec<String>) {
    let d = reg.domains.iter().find(|d| d.id == id).unwrap();
    let mut cands: Vec<String> = sources::spellings(d);
    if !d.inbox_key.is_empty() { cands.push(d.inbox_key.clone()); }
    let (mut lower, mut orig) = (vec![], vec![]);
    for c in cands {
        let resolves = reg.resolve(&c).as_deref() == Some(id) || (c == d.inbox_key && reg.resolve(&c).is_none());
        if resolves && !lower.contains(&norm(&c)) { lower.push(norm(&c)); orig.push(c.trim().to_string()); }
    }
    (lower, orig)
}

fn domains_doc(root: &Path) -> MResult<Value> {
    match util::read_json_opt(&root.join("config/domains.json")).map_err(MergeError::from)? {
        Some(v) => Ok(v),
        None => Ok(crate::base::config::builtin_domains(root)),
    }
}

/// Builds the frozen context: resolves the spaces, the post-merge registry and the sources.json rewrite.
/// `probe` ([`references`]): the source may be the default (nothing is written), and sources are
/// not planned (the console save judges connections from its own submitted list).
fn build_ctx(root: &Path, args: &MergeArgs, locale: Locale, probe: bool) -> MResult<(Ctx, Vec<String>)> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let old_doc = domains_doc(root)?;
    let old = Domains::parse(&old_doc).map_err(|e| MergeError::new("invalid", e.to_string()))?;
    let from = old.resolve(&args.from).ok_or_else(|| MergeError::new("not_found", t(format!("未知工作区：{}", args.from), format!("unknown workspace: {}", args.from))))?;
    let mut into = match args.into.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => old.resolve(raw).ok_or_else(|| MergeError::new("not_found", t(format!("未知目标空间：{raw}"), format!("unknown target space: {raw}"))))?,
        None => old.default_domain().id.clone(),
    };
    let (f, i) = (old.domains.iter().find(|d| d.id == from).unwrap(), old.domains.iter().find(|d| d.id == into).unwrap());
    // A probe of the only space has no other space to merge into: it is planned against a stand-in default.
    let stand_in = probe && from == into;
    if stand_in { into = PROBE_TARGET.into(); }
    let (into_label, into_inbox) = if stand_in { (PROBE_TARGET.to_string(), format!("inbox/.{PROBE_TARGET}")) } else { (i.label.clone(), i.inbox.trim_end_matches('/').to_string()) };
    let mut refusals = vec![];
    if from == into {
        let raw = args.from.trim();
        if norm(raw) != from { return Err(MergeError::new("invalid", t(format!("「{raw}」已是「{into}」的写法（可能已合并过）"), format!("'{raw}' already is a spelling of '{into}' (merged before?)")))); }
        return Err(MergeError::new("invalid", t(format!("来源与目标相同（{from}）"), format!("source and target are the same ({from})"))));
    }
    if f.is_default && !probe { return Err(MergeError::new("invalid", t(format!("「{from}」是默认空间，不能合并出去；先把别的空间设为默认"), format!("'{from}' is the default space and cannot be merged away; make another space the default first")))); }
    // Case-insensitive (APFS / NTFS): the source's inbox tree is moved and removed, so no other space's may sit in or around it.
    let overlaps = |a: &str, b: &str| { let (a, b) = (a.trim_end_matches('/').to_lowercase(), b.trim_end_matches('/').to_lowercase()); Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a) };
    if overlaps(&f.inbox, &into_inbox) { refusals.push(t(format!("来源与目标的 inbox_dir 重合或嵌套（{} / {}）", f.inbox, i.inbox), format!("the inbox_dir of source and target overlap ({} / {})", f.inbox, i.inbox))); }
    for o in old.domains.iter().filter(|o| o.id != from && o.id != into && overlaps(&f.inbox, &o.inbox)) {
        refusals.push(t(format!("「{from}」的 inbox_dir 与「{}」的重合或嵌套（{} / {}）", o.id, f.inbox, o.inbox), format!("the inbox_dir of '{from}' overlaps the one of '{}' ({} / {})", o.id, f.inbox, o.inbox)));
    }
    let (spellings, orig) = spellings_of(&old, &from);
    // New registry: `from` gone; every spelling that resolved to it becomes an alias of `into`.
    let mut new_doc = old_doc.clone();
    let mut aliases = vec![];
    {
        let list = new_doc["domains"].as_array_mut().unwrap();
        list.retain(|d| d["id"] != json!(from));
        if stand_in { list.push(json!({"id": PROBE_TARGET, "label": PROBE_TARGET, "is_default": true, "inbox_dir": into_inbox})); }
        let target = list.iter_mut().find(|d| d["id"] == json!(into)).unwrap();
        // A probe may remove the default (the console save names another default): keep the registry valid.
        if probe && f.is_default { target["is_default"] = json!(true); }
        let mut cur: Vec<Value> = target["aliases"].as_array().cloned().unwrap_or_default();
        for sp in &orig {
            if old.resolve(sp).as_deref() == Some(into.as_str()) { continue; }
            if cur.iter().any(|a| a.as_str().is_some_and(|a| norm(a) == norm(sp))) { continue; }
            cur.push(json!(sp));
            aliases.push(sp.clone());
        }
        target["aliases"] = Value::Array(cur);
    }
    let new = Domains::parse(&new_doc).map_err(|e| MergeError::new("refused", t(format!("合并后的域配置无效：{e}"), format!("the merged domain registry is invalid: {e}"))))?;
    for sp in &spellings {
        if new.message_domain(sp).as_deref() != Some(into.as_str()) {
            refusals.push(t(format!("写法「{sp}」合并后不会解析到「{into}」"), format!("spelling '{sp}' would not resolve to '{into}' after the merge")));
        }
    }
    let tag = match &args.tag {
        TagChoice::None => (None, None),
        TagChoice::Label(l) => {
            let l = l.trim().trim_start_matches(['#', '＃']).to_string();
            if !todos::valid_tag(&l) { return Err(MergeError::new("invalid", t(format!("标签「{l}」无效（1–32 个字母/数字/中文/_-/，至少含一个字母）"), format!("invalid tag '{l}' (1–32 letters / digits / CJK / _ - /, at least one letter)")))); }
            (Some(l), None)
        }
        TagChoice::Default => match todos::tag_from_label(&f.label) {
            Some(tag) => (Some(tag), None),
            None => (None, Some(t(format!("名称「{}」不能转成 #标签，迁入的待办不加标签（可用 --tag 指定）", f.label), format!("label '{}' is not a valid #tag; moved todos get no tag (use --tag)", f.label)))),
        },
    };
    let old_default_bucket = s(&rules::load(root).map_err(MergeError::from)?["default_bucket"]).trim().to_string();
    // The backup / journal directory is named after the stamp: never one an earlier (e.g. abandoned) merge used.
    let now = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let stamp = std::iter::once(now.clone()).chain((2..).map(|n| format!("{now}-{n}")))
        .find(|st| fs::symlink_metadata(backups_root(root).join(format!("domain-merge-{from}-{st}"))).is_err()).unwrap();
    let mut ctx = Ctx {
        from: from.clone(), into: into.clone(), from_label: f.label.clone(), into_label,
        from_inbox: f.inbox.trim_end_matches('/').into(), from_inbox_key: f.inbox_key.clone(), into_inbox,
        into_pool: memory::pool_domain(&new).as_deref() == Some(into.as_str()),
        spellings, aliases, tag: tag.0, tag_note: tag.1, stamp,
        old_domains: old_doc, new_domains: new_doc, old_default_bucket, sources_doc: None, sources_pre: String::new(), sources_notes: vec![], rekeys: vec![],
        card_dirs: vec![], legacy_scratch: vec![],
        valid_cards: json_files(&root.join("state/proposals").join(&from)).into_iter().filter_map(|p| {
            let doc = util::read_json(&p);
            let payload = serde_json::from_value::<crate::data::records::card::SessionProposalPayload>(doc["payload"].clone()).ok()?;
            (crate::work::proposals::compute_content_hash(&s(&doc["domain"]), &payload) == s(&doc["content_hash"])).then(|| s(&doc["id"]))
        }).collect(),
    };
    if !probe { plan_sources(root, &mut ctx, &old, &new, locale, &mut refusals)?; }
    (ctx.card_dirs, ctx.legacy_scratch) = card_dirs(root, &ctx)?;
    Ok((ctx, refusals))
}

/// Computes the sources.json rewrite and the collector re-keys (refusals: a second feishu / wecom, colliding mail
/// accounts, an invalid result).
fn plan_sources(root: &Path, ctx: &mut Ctx, old: &Domains, new: &Domains, locale: Locale, refusals: &mut Vec<String>) -> MResult<()> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let doc = sources::read_doc(root).map_err(|e| MergeError::new("refused", e))?;
    let conns = sources::connections(&doc, old, "sources.json").map_err(|e| MergeError::new("refused", e))?;
    if !conns.iter().any(|c| c.workspace == ctx.from) { return Ok(()); }
    let (from, into) = (ctx.from.clone(), ctx.into.clone());
    let mut out: Vec<Connection> = conns.iter().filter(|c| c.workspace != from).cloned().collect();
    for c in conns.iter().filter(|c| c.workspace == from) {
        let mut next = c.clone();
        next.workspace = into.clone();
        let target_has = |kind: &str, out: &[Connection]| out.iter().any(|o| o.workspace == into && o.kind == kind && o.primary);
        match c.kind.as_str() {
            "feishu" | "wecom" if target_has(&c.kind, &out) => {
                let k = sources::default_label(&c.kind, locale);
                refusals.push(t(format!("「{into}」已有{k}连接，「{from}」的{k}连接（{}）无法并入：一个空间只能有一个；请先删除其中一个", c.id),
                    format!("'{into}' already has a {k} connection; '{from}''s {k} connection ({}) cannot join it (one per space): delete one first", c.id)));
                continue;
            }
            "mail" if target_has("mail", &out) => {
                let target = out.iter_mut().find(|o| o.workspace == into && o.kind == "mail").unwrap();
                let taken: HashSet<String> = target.config["accounts"].as_array().into_iter().flatten().map(|a| s(&a["id"])).collect();
                let mut moved = vec![];
                for acct in c.config["accounts"].as_array().into_iter().flatten() {
                    let id = s(&acct["id"]);
                    if taken.contains(&id) {
                        refusals.push(t(format!("邮箱账号 id「{id}」在「{from}」和「{into}」中重复，请先给其中一个改名"), format!("mail account id '{id}' exists in both '{from}' and '{into}'; rename one first")));
                        continue;
                    }
                    let mut a = acct.clone();
                    if let Some(o) = a.as_object_mut() { o.shift_remove("enabled"); }
                    if sources::no_explicit_credential(&a) { a["keychain_service"] = json!(sources::mail_keychain_service(&from, &id)); }
                    if !c.enabled || acct["enabled"] == false { a["enabled"] = json!(false); }
                    moved.push(a);
                }
                if !target.enabled && c.enabled && !moved.is_empty() {
                    ctx.sources_notes.push(t(format!("「{into}」的邮件连接未启用：迁入的邮箱账号要启用该连接后才会同步"), format!("the mail connection of '{into}' is disabled: moved mailboxes sync only once it is enabled")));
                }
                let list = target.config["accounts"].as_array_mut();
                match list { Some(l) => l.extend(moved), None => target.config["accounts"] = json!(moved) }
                ctx.sources_notes.push(t(format!("邮件连接 {} 的账号并入 {}（凭据名保持不变）", c.id, target.id), format!("mailboxes of mail connection {} join {} (credential names kept)", c.id, target.id)));
                continue;
            }
            kind if sources::MULTI_INSTANCE.contains(&kind) && c.primary && target_has(kind, &out) => {
                next.primary = false;
                ctx.sources_notes.push(t(format!("连接 {} 在「{into}」中成为额外连接（主连接保持不变）", c.id), format!("connection {} becomes an extra connection in '{into}' (its primary stays)", c.id)));
            }
            _ => {}
        }
        sources::pin_default_credentials(c, &mut next);
        if next.config != c.config { ctx.sources_notes.push(t(format!("连接 {} 已固定原凭据名（Keychain / 环境变量），无需重新输入", c.id), format!("connection {} pins its old credential names (Keychain / env); nothing to re-enter", c.id))); }
        out.push(next);
    }
    // Keep the file order: replace each connection in place, dropping merged mail connections.
    let mut ordered: Vec<Connection> = vec![];
    for c in &conns { if let Some(n) = out.iter().find(|o| o.id == c.id) { ordered.push(n.clone()); } }
    let new_doc = sources::to_doc(&ordered, doc.get("wechat"), doc.as_object().unwrap());
    let checked = sources::connections(&new_doc, new, "sources.json").and_then(|c| sources::collectors(&c, new, "sources.json"));
    let new_cols = match checked {
        Ok(cols) => cols,
        Err(e) => { if refusals.is_empty() { refusals.push(t(format!("合并后的 sources.json 无效：{e}"), format!("the merged sources.json is invalid: {e}"))); } return Ok(()); }
    };
    let old_cols = sources::collectors(&conns, old, "sources.json").map_err(|e| MergeError::new("refused", e))?;
    for oc in old_cols.iter().filter(|c| c.domain == from) {
        let nc = new_cols.iter().find(|n| if oc.kind == "mail" { n.kind == "mail" && n.domain == into && n.account == oc.account } else { n.connection == oc.connection });
        let Some(nc) = nc else { continue };
        let seen = |c: &sources::Collector| (c.kind == "mail").then(|| crate::channels::sync::mail::seen_key(c));
        ctx.rekeys.push(Rekey {
            old_key: oc.source_key.clone(), new_key: nc.source_key.clone(),
            old_rel: oc.out_rel().to_string_lossy().replace('\\', "/"), new_rel: nc.out_rel().to_string_lossy().replace('\\', "/"),
            old_seen: seen(oc), new_seen: seen(nc),
        });
    }
    // Deepest first: extras live inside their primary's directory.
    ctx.rekeys.sort_by_key(|r| std::cmp::Reverse(r.old_rel.matches('/').count()));
    ctx.sources_doc = Some(new_doc);
    ctx.sources_pre = util::sha(util::read(&root.join("config/sources.json")).map_err(MergeError::from)?, 16);
    Ok(())
}

/// `session-workspaces/<from>` spelled raw and canonical.
fn ws_from_dirs(root: &Path, id: &str) -> Vec<PathBuf> {
    let ws = crate::data::projects::workspace_root(root);
    let mut out = vec![ws.join(id)];
    if let Ok(c) = util::canonicalize(&ws) && c != ws { out.push(c.join(id)); }
    out
}

/// This root's card directories under the shared `session-workspaces/<from>/`: every `from` card's id, plus any
/// directory this root's `from` records (cards, verifications, deliveries, runner sessions, chats, merge hints) point
/// into. Also the cards pointing at the legacy scratch dir itself.
pub(super) fn card_dirs(root: &Path, ctx: &Ctx) -> util::Result<(Vec<String>, Vec<String>)> {
    let bases = ws_from_dirs(root, &ctx.from);
    let is_from = |raw: &str| !raw.trim().is_empty() && ctx.spellings.contains(&norm(raw));
    let (mut dirs, mut legacy): (BTreeSet<String>, BTreeSet<String>) = (BTreeSet::new(), BTreeSet::new());
    fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
        match v { Value::String(x) => out.push(x), Value::Array(a) => a.iter().for_each(|x| strings(x, out)), Value::Object(o) => o.values().for_each(|x| strings(x, out)), _ => {} }
    }
    let mut docs: Vec<(Value, Option<String>)> = vec![];
    for p in json_files(&root.join("state/proposals").join(&ctx.from)) {
        let v = util::read_json(&p);
        let id = s(&v["id"]);
        if crate::data::records::card::valid_proposal_id(&id) { dirs.insert(id.clone()); }
        docs.push((v, Some(id)));
    }
    for d in ["state/verifications", "state/task_lessons"] { for p in json_files(&root.join(d).join(&ctx.from)) { docs.push((util::read_json(&p), None)); } }
    let mut deliveries = vec![];
    files_under(&root.join("state/deliverables").join(&ctx.from), &mut deliveries);
    for p in deliveries.iter().filter(|p| ext(p) == "json") { docs.push((util::read_json(p), None)); }
    docs.extend(sessions::records(root, &is_from)?.into_iter().map(|v| (v, None)));
    docs.push((util::read_json(&root.join("state/merge_hints.json")), None));
    for (v, card) in &docs {
        let mut list = vec![];
        strings(v, &mut list);
        for x in list {
            for b in &bases {
                let b = b.to_string_lossy();
                let Some(rest) = x.strip_prefix(b.as_ref()) else { continue };
                match rest.trim_start_matches('/').split('/').next().filter(|n| !n.is_empty()) {
                    Some(name) if rest.starts_with('/') && name != "." && name != ".." => { dirs.insert(name.to_string()); }
                    None if rest.is_empty() || rest == "/" => { if let Some(c) = card { legacy.insert(c.clone()); } }
                    _ => {}
                }
            }
        }
    }
    Ok((dirs.into_iter().collect(), legacy.into_iter().collect()))
}

pub(super) fn in_flight(root: &Path, ctx: &Ctx, locale: Locale, hold: bool) -> MResult<Vec<Lock>> {
    let t = |zh: String, en: String| tr(locale, zh, en);
    let is_from = |raw: &str| !raw.trim().is_empty() && ctx.spellings.contains(&norm(raw));
    let mut busy = vec![];
    let mut held = vec![];
    match Lock::wait(&root.join("state/locks/sync.lock"), 0.0).map_err(MergeError::from)? {
        Some(l) => if hold { held.push(l) },
        None => busy.push(t("数据源同步正在进行（sync.lock）".into(), "a source sync is running (sync.lock)".into())),
    }
    let (chats, running) = sessions::in_use(root, &is_from)?;
    // A scheduled task's topic is stored only when its first run ends, with the workspace that run began in.
    let topics = scheduled_tasks::list(root)?.into_iter().filter(|t| is_from(&t.domain)).map(|t| t.session_id);
    for sid in chats.into_iter().chain(topics).collect::<BTreeSet<_>>() {
        match Lock::wait(&root.join("state/locks").join(format!("chat-{sid}.lock")), 0.0).map_err(MergeError::from)? {
            Some(l) => if hold { held.push(l) },
            None => busy.push(t(format!("对话 {sid} 正在运行"), format!("chat session {sid} is running"))),
        }
    }
    for p in json_files(&root.join("state/chat_queue")) {
        if util::read_json(&p)["items"].as_array().into_iter().flatten().any(|i| is_from(&s(&i["domain"]))) {
            busy.push(t(format!("对话 {} 还有排队消息", p.file_stem().unwrap().to_string_lossy()), format!("chat session {} has queued messages", p.file_stem().unwrap().to_string_lossy())));
        }
    }
    for p in json_files(&root.join("state/sessions/queues")) {
        let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
        if Scope::split_stem(&stem).is_some_and(|(_, d, _)| is_from(d)) && util::read_json(&p)["items"].as_array().is_some_and(|a| !a.is_empty()) {
            busy.push(t(format!("待办会话 {stem} 还有排队轮次"), format!("todo session {stem} has queued turns")));
        }
    }
    for id in running { busy.push(t(format!("任务会话 {id} 正在运行"), format!("task session {id} is running"))); }
    for p in json_files(&root.join("state/proposals").join(&ctx.from)) {
        let v = util::read_json(&p);
        if v["status"] == "executing" || v["receipt"]["session_status"] == "running" {
            busy.push(t(format!("任务卡 {} 的会话正在执行", s(&v["id"])), format!("the session of card {} is executing", s(&v["id"]))));
        }
    }
    if crate::work::dispatch_records::unsent(root, is_from)? { busy.push(t("还有派往该工作区的任务在排队".into(), "work dispatched to this workspace is still waiting".into())); }
    if !busy.is_empty() {
        let mut e = MergeError::new("busy", t(format!("「{}」还有进行中的工作，请等它们结束（或停止）后再合并", ctx.from), format!("'{}' still has work in flight; wait for it (or stop it) and retry", ctx.from)));
        e.reasons = busy;
        return Err(e);
    }
    Ok(held)
}

/// A resumed merge runs with the options it was planned with: different `--into` / `--tag` are refused.
fn check_resume_args(root: &Path, args: &MergeArgs, ctx: &Ctx, locale: Locale) -> MResult<()> {
    let into_ok = args.into.as_deref().map(str::trim).filter(|s| !s.is_empty()).is_none_or(|raw| {
        norm(raw) == ctx.into || domains_doc(root).ok().and_then(|d| Domains::parse(&d).ok()).and_then(|r| r.resolve(raw)).as_deref() == Some(ctx.into.as_str())
    });
    let tag_ok = match &args.tag {
        TagChoice::Default => true,
        TagChoice::None => ctx.tag.is_none(),
        TagChoice::Label(l) => ctx.tag.as_deref() == Some(l.trim().trim_start_matches(['#', '＃'])),
    };
    if into_ok && tag_ok { return Ok(()); }
    Err(MergeError::new("invalid", tr(locale,
        format!("「{}」有一次未完成的合并（并入「{}」，标签 {}）：请用相同的选项重新运行以完成它", ctx.from, ctx.into, ctx.tag.as_deref().unwrap_or("无")),
        format!("an unfinished merge of '{}' exists (into '{}', tag {}): rerun with the same options to finish it", ctx.from, ctx.into, ctx.tag.as_deref().unwrap_or("none")))))
}

pub(super) fn new_run(root: &Path, ctx: Ctx, live: bool, resume: bool, locale: Locale) -> MResult<Run<'_>> {
    let new = Domains::parse(&ctx.new_domains).map_err(|e| MergeError::new("invalid", e.to_string()))?;
    let paths = moved_prefixes(root, &ctx);
    Ok(Run { root, ctx, new, live, resume, tolerant: false, probe: false, locale, actions: vec![], notices: vec![], refusals: vec![], touched: BTreeSet::new(), paths })
}

/// Old → new prefixes of every directory the merge moves: snapshot re-keys first (most specific), then the inbox, the
/// per-domain state directories and the task-session directories, each relative and absolute (raw and canonical root).
fn moved_prefixes(root: &Path, ctx: &Ctx) -> Vec<(String, String)> {
    let mut rel: Vec<(String, String)> = ctx.rekeys.iter().filter(|r| r.old_rel != r.new_rel).map(|r| (format!("{}/", r.old_rel), format!("{}/", r.new_rel))).collect();
    rel.push((format!("{}/", ctx.from_inbox), format!("{}/", ctx.into_inbox)));
    rel.extend(STATE_DIRS.iter().map(|d| (format!("state/{d}/{}/", ctx.from), format!("state/{d}/{}/", ctx.into))));
    let mut roots = vec![root.to_path_buf()];
    if let Ok(c) = util::canonicalize(root) && c != root { roots.push(c); }
    let abs = |base: &Path, r: &str| format!("{}/", base.join(r.trim_end_matches('/')).to_string_lossy());
    let mut out: Vec<(String, String)> = vec![];
    for base in &roots { out.extend(rel.iter().map(|(a, b)| (abs(base, a), abs(base, b)))); }
    // Only this root's card directories (the shared `<from>/` scratch dir itself and foreign entries stay put).
    let ws = crate::data::projects::workspace_root(root);
    let mut wss = vec![ws.clone()];
    if let Ok(c) = util::canonicalize(&ws) && c != ws { wss.push(c); }
    for w in wss {
        for name in &ctx.card_dirs { out.push((abs(&w.join(&ctx.from), name), abs(&w.join(&ctx.into), name))); }
    }
    out.extend(rel);
    out
}

fn plan_of(run: Run) -> MergePlan {
    let mut notices = run.ctx.sources_notes.clone();
    notices.extend(run.ctx.tag_note.clone());
    notices.extend(run.notices);
    let mut seen = HashSet::new();
    notices.retain(|n| seen.insert(n.clone()));
    MergePlan {
        from: run.ctx.from, into: run.ctx.into, from_label: run.ctx.from_label, into_label: run.ctx.into_label,
        tag: run.ctx.tag, aliases: run.ctx.aliases, actions: run.actions,
        notices, resume: run.resume,
    }
}

/// Plan-time safety net: any path under the data root named after the source (a spelling or its inbox basename, as a
/// whole component or a file stem) that no step handles is listed as an unknown store, so new stores are never
/// silently left behind. Skips backups / archives / locks, append-only logs and WeChat message history.
fn sweep_unknown(run: &mut Run) {
    for f in unknown_stores(run) {
        let n = run.t(format!("未知存储，未迁移：{f}"), format!("unknown store, not migrated: {f}"));
        run.notices.push(n);
    }
}

/// The paths [`sweep_unknown`] reports (relative). A probe skips directories without any file.
fn unknown_stores(run: &Run) -> Vec<String> {
    fn walk(run: &Run, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let rel = rel_of(run.root, &p);
            // The conversation database (with its -wal / -shm) is read by `sessions`.
            if rel.starts_with(crate::data::session_store::DB_FILE) { continue; }
            if ["state/backups", "state/archived-snapshots", "state/locks", "state/search.db", "state/views"].iter().any(|x| rel == *x || rel.starts_with(&format!("{x}/"))) { continue; }
            let is_dir = util::real_dir(&p);
            if !is_dir && ((rel.starts_with("state/") && (rel.ends_with(".jsonl") || rel.ends_with(".log"))) || (rel.starts_with("inbox/wechat/") && rel != "inbox/wechat/buckets.json")) { continue; }
            let handled = run.touched.iter().any(|t| rel == *t || rel.starts_with(&format!("{t}/")));
            if handled { continue; }
            let name = e.file_name().to_string_lossy().to_lowercase();
            let stem = name.split('.').next().unwrap_or("").to_string();
            if run.ctx.spellings.contains(&name) || run.ctx.spellings.contains(&stem) {
                let empty = run.probe && is_dir && { let mut files = vec![]; files_under(&p, &mut files); files.is_empty() };
                if !empty { out.push(rel); }
                continue;
            }
            if is_dir { walk(run, &p, out); }
        }
    }
    let mut found = vec![];
    walk(run, run.root, &mut found);
    // The task-session root (inside the data root only in tests) is handled by `session_workspaces`, per card.
    let ws = rel_of(run.root, &crate::data::projects::workspace_root(run.root));
    found.retain(|f| f != &ws && !f.starts_with(&format!("{ws}/")));
    found
}

/// Where workspace `id` is still referenced, one owner-facing line per store (empty = nothing but the registry entry and
/// files every workspace has). The single list of stores is the merge's own: a dry, never-writing walk of [`STEPS`]
/// marked `reference` (as if merging into `into`, another existing space), plus every unknown store named after it.
/// Used to refuse deleting a workspace that should be merged instead; expensive (walks the data root), so callers run
/// it only when a workspace is actually removed. Refusals of the merge itself (clashes with `into`) are ignored.
pub fn references(root: &Path, id: &str, into: &str) -> MResult<Vec<String>> {
    count_reference_scan();
    let locale = crate::base::runtime::locale(root);
    let args = MergeArgs { from: id.into(), into: Some(into.into()), tag: TagChoice::None };
    let (ctx, _) = build_ctx(root, &args, locale, true)?;
    let mut run = new_run(root, ctx, false, false, locale)?;
    run.probe = true;
    // A step that cannot migrate something (a clash with the stand-in target) refuses instead of acting: that store is
    // still referenced too.
    let mut clashes = vec![];
    for step in STEPS {
        (step.run)(&mut run)?;
        let refused = std::mem::take(&mut run.refusals);
        if step.reference { clashes.extend(refused); }
    }
    let mut out: Vec<String> = run.actions.iter().filter(|a| STEPS.iter().any(|s| s.id == a.step && s.reference)).map(|a| a.summary.clone()).collect();
    out.extend(clashes);
    for f in unknown_stores(&run) { out.push(run.t(format!("{f}（未知存储）"), format!("{f} (unknown store)"))); }
    Ok(out)
}

/// What [`dry`] found: the plan, the frozen context, the paths a live run touches, and the journal (with its directory)
/// of the interrupted merge it resumes.
pub(super) struct Dry { pub(super) plan: MergePlan, pub(super) ctx: Ctx, pub(super) touched: BTreeSet<String>, pub(super) journal: Option<(PathBuf, Journal)> }

/// Dry run: every refusal, then the plan. Writes nothing. A resumed merge (its in-progress journal) keeps its frozen
/// plan and options, and is checked like a fresh one for every step not done yet: work in flight, refusals (only the
/// step an interrupted run had begun tolerates its own partial output).
pub(super) fn dry(root: &Path, args: &MergeArgs, locale: Locale) -> MResult<Dry> {
    let journal = find_journal(root, &args.from);
    let (ctx, mut refusals) = match &journal {
        Some((_, j)) => { check_resume_args(root, args, &j.ctx, locale)?; (j.ctx.clone(), vec![]) }
        None => build_ctx(root, args, locale, false)?,
    };
    in_flight(root, &ctx, locale, false)?;
    let mut run = new_run(root, ctx.clone(), false, journal.is_some(), locale)?;
    for step in STEPS {
        if let Some((_, j)) = &journal && j.done.iter().any(|d| d == step.id) { continue; }
        run.tolerant = journal.as_ref().is_some_and(|(_, j)| j.current.as_deref() == Some(step.id));
        (step.run)(&mut run)?;
    }
    run.tolerant = false;
    if journal.is_none() { sweep_unknown(&mut run); }
    refusals.append(&mut run.refusals);
    if !refusals.is_empty() {
        let mut e = MergeError::new("refused", tr(locale, format!("不能合并「{}」：", ctx.from), format!("cannot merge '{}':", ctx.from)));
        e.reasons = refusals;
        return Err(e);
    }
    let touched = std::mem::take(&mut run.touched);
    Ok(Dry { plan: plan_of(run), ctx, touched, journal })
}

/// Dry run: the full plan (actions, notices) or why the merge cannot run.
pub fn plan(root: &Path, args: &MergeArgs) -> MResult<MergePlan> {
    let locale = crate::base::runtime::locale(root);
    dry(root, args, locale).map(|d| d.plan)
}
