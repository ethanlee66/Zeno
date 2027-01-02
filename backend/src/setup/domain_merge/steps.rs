//! The merge steps (`STEPS`), one idempotent function per store, and their helpers.
use super::{Rekey, Run, STATE_DIRS, ext, files_under, json_files, move_merge, norm, rel_of, rows, sessions};
use crate::{base::{config::Domains, rules, util::{self, Lock, s}}, data::{records::scope::Scope, scheduled_tasks, todos}, knowledge::memory};
use serde_json::{Value, json};
use std::{fs, path::{Path, PathBuf}};

/// Every `.json` / `.jsonl` file under each of `dirs` whose domain values or stored paths name the source, with its
/// rewritten bytes (each file parsed once). Nothing is written: callers touch the paths (plan / backup) and, live,
/// write the bytes.
fn tree_rewrites(run: &Run, dirs: &[&Path]) -> util::Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = vec![];
    for d in dirs { files_under(d, &mut files); }
    let mut out = vec![];
    for f in files.into_iter().filter(|f| matches!(ext(f), "json" | "jsonl")) {
        let Ok(text) = fs::read_to_string(&f) else { continue };
        let next = if ext(&f) == "json" {
            let Ok(mut v) = serde_json::from_str::<Value>(&text) else { continue };
            if run.rewrite_values(&mut v) == 0 { continue; }
            let mut b = serde_json::to_vec_pretty(&v).map_err(|e| e.to_string())?;
            b.push(b'\n');
            b
        } else {
            let (mut n, mut lines) = (0, vec![]);
            for line in text.lines() {
                let mut v = serde_json::from_str::<Value>(line).unwrap_or(Value::Null);
                if !v.is_null() && run.rewrite_values(&mut v) > 0 { n += 1; lines.push(serde_json::to_string(&v).map_err(|e| e.to_string())?); }
                else { lines.push(line.to_string()); }
            }
            if n == 0 { continue; }
            format!("{}\n", lines.join("\n")).into_bytes()
        };
        out.push((f, next));
    }
    Ok(out)
}

/// Rewrites the records under `src` (the source's folder, moved into `dst` by a live run) and `dst` (the target's own
/// files, rewritten in place) that name the source. The plan scans both so every file the live run rewrites (scanning
/// `dst` only, after the move) is touched and backed up first; returns how many files were (or would be) rewritten.
fn rewrite_records(run: &mut Run, src: &Path, dst: &Path) -> util::Result<usize> {
    let hits = if run.live { tree_rewrites(run, &[dst])? } else { tree_rewrites(run, &[src, dst])? };
    for (p, _) in &hits { let rel = rel_of(run.root, p); run.touch(rel); }
    let n = hits.len();
    if run.live { for (p, next) in hits { util::atomic_write(&p, &next)?; } }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------------------------------------------

pub(super) fn step_sources(run: &mut Run) -> util::Result<()> {
    let Some(doc) = run.ctx.sources_doc.clone() else { return Ok(()) };
    let cur = run.read_json("config/sources.json")?.unwrap_or_default();
    if cur == doc { return Ok(()); }
    // A resumed merge never overwrites edits made since it was planned.
    if util::sha(util::read(&run.path("config/sources.json"))?, 16) != run.ctx.sources_pre {
        return Err(run.t("config/sources.json 在合并开始后被修改过，已停止：请恢复备份中的版本或手动完成该步骤后重试".into(),
            "config/sources.json changed after the merge started; stopped: restore the backed-up copy or finish this step by hand, then rerun".into()));
    }
    run.touch("config/sources.json");
    let n = cur["connections"].as_array().into_iter().flatten().filter(|c| run.is_from(&s(&c["workspace"]))).count();
    let summary = run.t(format!("{n} 个数据源连接改到「{}」", run.ctx.into), format!("{n} source connection(s) move to '{}'", run.ctx.into));
    run.act("sources", summary, vec!["config/sources.json".into()]);
    if run.live { run.write_json("config/sources.json", &doc)?; }
    Ok(())
}

pub(super) fn step_snapshots(run: &mut Run) -> util::Result<()> {
    let (rekeys, mut moved) = (run.ctx.rekeys.clone(), vec![]);
    if rekeys.is_empty() { return Ok(()); }
    for r in &rekeys {
        if r.old_rel == r.new_rel { continue; }
        let (src, dst) = (run.path(&r.old_rel), run.path(&r.new_rel));
        if fs::symlink_metadata(&src).is_err() { continue; }
        let mut conflicts = vec![];
        move_merge(&src, &dst, false, &mut conflicts)?;
        // An extra's directory sits inside its primary's: it was (or will be) moved by its own re-key first.
        let extras: Vec<&Rekey> = rekeys.iter().filter(|o| o.old_rel.starts_with(&format!("{}/", r.old_rel))).collect();
        conflicts.retain(|(a, b)| !extras.iter().any(|e| a.starts_with(run.path(&e.old_rel))) && rows::merged_path(run, b).is_none());
        if !conflicts.is_empty() && !run.tolerant {
            let c = rel_of(run.root, &conflicts[0].1);
            run.refusals.push(run.t(format!("快照目录冲突：{c} 已存在"), format!("snapshot path conflict: {c} already exists")));
            continue;
        }
        run.touch(r.old_rel.clone());
        moved.push(format!("{} → {}", r.old_rel, r.new_rel));
        if run.live {
            let mut conflicts = vec![];
            move_merge(&src, &dst, true, &mut conflicts)?;
            for c in conflicts { rows::keep(run, c)?; }
        }
    }
    if !moved.is_empty() {
        let s = run.t(format!("移动 {} 个快照目录（历史仍可检索）", moved.len()), format!("move {} snapshot dir(s) (history stays searchable)", moved.len()));
        run.act("snapshots", s, moved);
    }
    // Sync state: cursors / per-source results / daily counts keyed by source key; mail seen sets by namespace.
    let mut status = run.read_json("state/sync_status.json")?.unwrap_or_default();
    let mut n = 0;
    for sec in ["cursors", "sources", "daily_increments"] {
        let Some(o) = status.get_mut(sec).and_then(Value::as_object_mut) else { continue };
        for r in &rekeys {
            if let Some(v) = o.shift_remove(&r.old_key) { if !o.contains_key(&r.new_key) { o.insert(r.new_key.clone(), v); } n += 1; }
        }
    }
    if n > 0 {
        run.touch("state/sync_status.json");
        let s = run.t(format!("同步游标与状态改到新的 source key（{n} 项）"), format!("re-key {n} sync cursor / status entries"));
        run.act("snapshots", s, vec!["state/sync_status.json".into()]);
        if run.live { run.write_json("state/sync_status.json", &status)?; }
    }
    let mut seen = run.read_json("state/seen_ids.json")?.unwrap_or_default();
    let mut m = 0;
    if let Some(o) = seen.as_object_mut() {
        for r in &rekeys {
            let (Some(a), Some(b)) = (&r.old_seen, &r.new_seen) else { continue };
            if a == b { continue; }
            if let Some(v) = o.shift_remove(a) { if !o.contains_key(b) { o.insert(b.clone(), v); } m += 1; }
        }
    }
    if m > 0 {
        run.touch("state/seen_ids.json");
        let s = run.t(format!("邮件去重记录改到新命名空间（{m} 项）"), format!("re-key {m} mail seen set(s)"));
        run.act("snapshots", s, vec!["state/seen_ids.json".into()]);
        if run.live { run.write_json("state/seen_ids.json", &seen)?; }
    }
    Ok(())
}

/// Moves `abs` (a leftover that cannot join the target) to `state/archived-snapshots/<stamp>/<from>/<rel>`.
pub(super) fn archive_path(run: &mut Run, abs: &Path) -> util::Result<String> {
    let dest = run.archive_dir().join(rel_of(run.root, abs));
    let dest = std::iter::once(dest.clone()).chain((2..).map(|n| PathBuf::from(format!("{}-{n}", dest.display())))).find(|p| fs::symlink_metadata(p).is_err()).unwrap();
    if run.live {
        fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::rename(abs, &dest).map_err(|e| format!("archive {}: {e}", abs.display()))?;
    }
    let r = rel_of(run.root, &dest);
    let n = run.t(format!("无法并入的文件已移到 {r}"), format!("a file that could not be merged was moved to {r}"));
    run.notices.push(n);
    Ok(r)
}

pub(super) fn step_inbox(run: &mut Run) -> util::Result<()> {
    let (src, dst) = (run.path(&run.ctx.from_inbox), run.path(&run.ctx.into_inbox));
    if util::real_dir(&src) {
        let mut files = vec![];
        files_under(&src, &mut files);
        // Every workspace has the per-domain WeChat summary (rewritten by each sync): not a reference of its own.
        if run.probe { files.retain(|f| !bookkeeping(f) && (f.parent() != Some(src.as_path()) || f.file_name().is_none_or(|n| n != "wechat_today.json"))); }
        let count = files.len();
        run.touch(run.ctx.from_inbox.clone());
        if count > 0 || run.live {
            let s = run.t(format!("{} 中其余 {count} 个文件并入 {}", run.ctx.from_inbox, run.ctx.into_inbox), format!("move the other {count} file(s) of {} into {}", run.ctx.from_inbox, run.ctx.into_inbox));
            run.act("inbox", s, vec![run.ctx.from_inbox.clone()]);
        }
        for e in fs::read_dir(&src).into_iter().flatten().flatten() {
            let name = e.file_name();
            // Rewritten by every WeChat sync for each domain; the target has its own.
            if name == "wechat_today.json" { if run.live { fs::remove_file(e.path()).map_err(|e| e.to_string())?; } continue; }
            let mut conflicts = vec![];
            move_merge(&e.path(), &dst.join(&name), run.live, &mut conflicts)?;
            for c in conflicts { rows::keep(run, c)?; }
        }
        if run.live {
            let mut left = vec![];
            files_under(&src, &mut left);
            if left.is_empty() { fs::remove_dir_all(&src).map_err(|e| e.to_string())?; } else { for f in left { archive_path(run, &f)?; } let _ = fs::remove_dir_all(&src); }
        }
    }
    // Moved snapshots still name the source in their `domain` field (feishu: inbox key, mail: id). A probe counted
    // those files above already.
    if run.probe { return Ok(()); }
    let n = rewrite_records(run, &src, &dst)?;
    if n > 0 {
        let s = run.t(format!("改写 {n} 个快照文件里的工作区标记"), format!("rewrite the workspace field of {n} snapshot file(s)"));
        run.act("inbox", s, vec![]);
    }
    Ok(())
}

pub(super) fn step_buckets(run: &mut Run) -> util::Result<()> {
    let path = rules::path(run.root);
    let Some(doc) = util::read_json_opt(&path)? else { return Ok(()) };
    let n = doc["buckets"].as_object().into_iter().flatten().filter(|(_, b)| run.is_from(&s(&b["domain"]))).count();
    if n == 0 { return Ok(()); }
    let mut next = doc.clone();
    for (_, b) in next["buckets"].as_object_mut().into_iter().flatten() {
        if run.is_from(&s(&b["domain"])) { b["domain"] = json!(run.ctx.into); }
    }
    let norm_doc = rules::normalize_fields(&next, &run.new, true, false).map_err(|(m, f)| format!("buckets.json ({f}): {m}"))?;
    let arranged = rules::arrange(&norm_doc, &run.new, &run.ctx.old_default_bucket);
    run.touch("inbox/wechat/buckets.json");
    let s = run.t(format!("{n} 条微信分流规则改到「{}」（按工作区顺序重排）", run.ctx.into), format!("{n} WeChat routing rule(s) move to '{}' (re-sorted by workspace order)", run.ctx.into));
    run.act("buckets", s, vec!["inbox/wechat/buckets.json".into()]);
    if run.live { util::write_json(&path, &arranged)?; }
    Ok(())
}

/// Removes the source from an include list (`domains`); a list that would become empty (= every domain) names the
/// target instead. Returns whether it changed.
fn drop_from_include(run: &Run, list: &mut Value, notes: &mut Vec<String>, what: &str) -> bool {
    let Some(a) = list.as_array_mut() else { return false };
    if !a.iter().any(|x| x.as_str().is_some_and(|x| run.is_from(x))) { return false; }
    a.retain(|x| !x.as_str().is_some_and(|x| run.is_from(x)));
    if a.is_empty() {
        a.push(json!(run.ctx.into));
        notes.push(run.t(format!("{what}：只列了「{}」，改为「{}」（空列表会变成所有空间）", run.ctx.from, run.ctx.into), format!("{what}: listed only '{}', now lists '{}' (an empty list would mean every space)", run.ctx.from, run.ctx.into)));
    } else {
        notes.push(run.t(format!("{what}：移除「{}」（其事项并入「{}」后按「{}」的设置处理）", run.ctx.from, run.ctx.into, run.ctx.into), format!("{what}: removed '{}' (its items follow '{}''s setting now)", run.ctx.from, run.ctx.into)));
    }
    true
}
fn drop_from_exclude(run: &Run, list: &mut Value, notes: &mut Vec<String>, what: &str) -> bool {
    let Some(a) = list.as_array_mut() else { return false };
    if !a.iter().any(|x| x.as_str().is_some_and(|x| run.is_from(x))) { return false; }
    a.retain(|x| !x.as_str().is_some_and(|x| run.is_from(x)));
    notes.push(run.t(format!("{what}：移除排除项「{}」（否则会排除整个「{}」）；迁入的事项按「{}」的设置处理", run.ctx.from, run.ctx.into, run.ctx.into), format!("{what}: removed the exclusion of '{}' (it would exclude all of '{}'); moved items follow '{}''s setting", run.ctx.from, run.ctx.into, run.ctx.into)));
    true
}

pub(super) fn step_events(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/events.json")? else { return Ok(()) };
    let mut notes = vec![];
    let mut changed = false;
    for (ptr, what) in [("/coding_loop", "coding_loop"), ("/coding_loop/general", "coding_loop.general")] {
        let Some(sec) = doc.pointer_mut(ptr) else { continue };
        let mut inc = sec["domains"].take();
        if drop_from_include(run, &mut inc, &mut notes, &format!("{what}.domains")) { changed = true; }
        if !inc.is_null() { sec["domains"] = inc; }
        let mut exc = sec["exclude_domains"].take();
        if drop_from_exclude(run, &mut exc, &mut notes, &format!("{what}.exclude_domains")) { changed = true; }
        if !exc.is_null() { sec["exclude_domains"] = exc; }
    }
    if !changed { return Ok(()); }
    run.touch("config/events.json");
    let s = run.t("改写 events.json 中的工作区引用".into(), "rewrite workspace references in events.json".into());
    run.act("events", s, vec!["config/events.json".into()]);
    run.notices.extend(notes);
    if run.live { run.write_json("config/events.json", &doc)?; }
    Ok(())
}

pub(super) fn step_memory_config(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/memory.json")? else { return Ok(()) };
    let mut notes = vec![];
    let Some(sec) = doc.get_mut("dreaming") else { return Ok(()) };
    let mut list = sec["domains"].take();
    let changed = drop_from_include(run, &mut list, &mut notes, "memory.dreaming.domains");
    if !list.is_null() { sec["domains"] = list; }
    if !changed { return Ok(()); }
    run.touch("config/memory.json");
    let s = run.t("改写 memory.json 的做梦范围".into(), "rewrite the dreaming scope in memory.json".into());
    run.act("memory_config", s, vec!["config/memory.json".into()]);
    run.notices.extend(notes);
    if run.live { run.write_json("config/memory.json", &doc)?; }
    Ok(())
}

pub(super) fn step_notes(run: &mut Run) -> util::Result<()> {
    let Some(mut doc) = run.read_json("config/notes.json")? else { return Ok(()) };
    let Some(map) = doc.get_mut("domains").and_then(Value::as_object_mut) else { return Ok(()) };
    let keys: Vec<String> = map.keys().filter(|k| run.is_from(k)).cloned().collect();
    if keys.is_empty() { return Ok(()); }
    let into = run.ctx.into.clone();
    if map.contains_key(&into) || map.keys().any(|k| k != &into && run.new.resolve(k).as_deref() == Some(into.as_str()) && !run.is_from(k)) {
        // One atomic write: never a partial output of its own, so a resumed run refuses too.
        let r = run.t(format!("「{}」和「{into}」都配置了 Obsidian Vault，请先删除其中一个", run.ctx.from), format!("both '{}' and '{into}' have an Obsidian vault configured; remove one first", run.ctx.from));
        run.refusals.push(r);
        return Ok(());
    }
    for k in keys { let v = map.shift_remove(&k).unwrap(); map.insert(into.clone(), v); }
    run.touch("config/notes.json");
    let s = run.t(format!("Obsidian Vault 配置改到「{into}」"), format!("the Obsidian vault configuration moves to '{into}'"));
    run.act("notes", s, vec!["config/notes.json".into()]);
    if run.live { run.write_json("config/notes.json", &doc)?; }
    Ok(())
}

/// Rewrites one JSON config file with [`Run::rewrite_values`].
fn rewrite_config(run: &mut Run, step: &'static str, rel: &str) -> util::Result<()> {
    let Some(mut doc) = run.read_json(rel)? else { return Ok(()) };
    let n = run.rewrite_values(&mut doc);
    if n == 0 { return Ok(()); }
    run.touch(rel);
    let s = run.t(format!("改写 {rel} 中 {n} 处工作区引用"), format!("rewrite {n} workspace reference(s) in {rel}"));
    run.act(step, s, vec![rel.into()]);
    if run.live { run.write_json(rel, &doc)?; }
    Ok(())
}

pub(super) fn step_personas(run: &mut Run) -> util::Result<()> { rewrite_config(run, "personas", "config/personas.json") }

pub(super) fn step_crews(run: &mut Run) -> util::Result<()> { rewrite_config(run, "crews", crate::data::crews::FILE) }

pub(super) fn step_hooks_bot(run: &mut Run) -> util::Result<()> {
    rewrite_config(run, "hooks_bot", "config/hooks.json")?;
    rewrite_config(run, "hooks_bot", "config/bot.json")
}

/// Rewrites the `domains:` of a skill's front matter (inline `[a, b]` or a block list).
fn rewrite_skill(run: &Run, text: &str) -> Option<String> {
    let body = text.strip_prefix("---\n")?;
    let end = body.find("\n---")?;
    let (fm, rest) = (&body[..end], &body[end..]);
    let mut out = vec![];
    let (mut changed, mut in_list, mut have_into) = (false, false, false);
    for line in fm.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("domains:") {
            let v = v.trim();
            in_list = v.is_empty();
            if !in_list {
                let inner = v.trim_start_matches('[').trim_end_matches(']');
                let mut items: Vec<String> = vec![];
                for p in inner.split(',').map(|p| p.trim().trim_matches(['"', '\'']).trim().to_string()).filter(|p| !p.is_empty()) {
                    let p = if run.is_from(&p) { changed = true; run.ctx.into.clone() } else { p };
                    if !items.contains(&p) { items.push(p); }
                }
                out.push(format!("domains: [{}]", items.join(", ")));
                continue;
            }
            out.push(line.to_string());
            continue;
        }
        if in_list && let Some(item) = t.strip_prefix("- ") {
            let item = item.trim().trim_matches(['"', '\'']).trim();
            if item == run.ctx.into { have_into = true; }
            if run.is_from(item) {
                changed = true;
                if have_into { continue; }
                have_into = true;
                out.push(line.replacen(item, &run.ctx.into, 1));
                continue;
            }
        } else if !t.is_empty() { in_list = false; }
        out.push(line.to_string());
    }
    changed.then(|| format!("---\n{}{rest}", out.join("\n")))
}

pub(super) fn step_skills(run: &mut Run) -> util::Result<()> {
    let mut hits = vec![];
    for e in fs::read_dir(run.path("skills/local")).into_iter().flatten().flatten() {
        let p = e.path().join("SKILL.md");
        let Ok(text) = fs::read_to_string(&p) else { continue };
        if let Some(next) = rewrite_skill(run, &text.replace("\r\n", "\n")) { hits.push((p, next)); }
    }
    if hits.is_empty() { return Ok(()); }
    let rels: Vec<String> = hits.iter().map(|(p, _)| rel_of(run.root, p)).collect();
    for r in &rels { run.touch(r.clone()); }
    let s = run.t(format!("{} 个本地技能的适用空间改为「{}」", hits.len(), run.ctx.into), format!("{} local skill(s) now apply to '{}'", hits.len(), run.ctx.into));
    run.act("skills", s, rels);
    if run.live { for (p, next) in hits { util::atomic_write(&p, next.as_bytes())?; } }
    Ok(())
}

/// Moves the source's entries of `config/repos.json` to the target; a repository the target already registers keeps the
/// target's settings and gains the source's keywords.
pub(super) fn step_repos(run: &mut Run) -> util::Result<()> {
    let rel = crate::data::projects::REPOS_FILE;
    let parsed = crate::data::projects::read_repos(run.root).and_then(|doc| doc.map(|d| crate::data::projects::parse_repos(&d, &run.new).map(|_| d)).transpose());
    let mut doc = match parsed {
        Ok(Some(d)) => d,
        Ok(None) => return Ok(()),
        // One atomic write: never a partial output of its own, so a resumed run refuses too.
        Err(e) => { run.refusals.push(e); return Ok(()); }
    };
    let into = run.ctx.into.clone();
    let canon = |r: &Value| crate::data::projects::canonical_path(&s(&r["path"]));
    let in_target = |ws: &Value| match s(ws).trim() { "" => run.new.default_domain().id == into, w => !run.is_from(w) && run.new.resolve(w).as_deref() == Some(into.as_str()) };
    let mut out: Vec<Value> = doc["repos"].as_array().cloned().unwrap_or_default();
    let (moving, mut folded) = (out.iter().filter(|r| run.is_from(&s(&r["workspace"]))).count(), vec![]);
    if moving == 0 { return Ok(()); }
    while let Some(i) = out.iter().position(|r| run.is_from(&s(&r["workspace"]))) {
        let at = canon(&out[i]);
        let Some(k) = out.iter().position(|r| in_target(&r["workspace"]) && canon(r) == at) else { out[i]["workspace"] = json!(into); continue };
        let src = out[i].clone();
        let words = |r: &Value| r["keywords"].as_array().into_iter().flatten().map(|k| s(k).trim().to_string()).filter(|k| !k.is_empty()).collect::<Vec<_>>();
        let mut kws = words(&out[k]);
        crate::data::projects::union_keywords(&mut kws, words(&src));
        if !kws.is_empty() { out[k]["keywords"] = json!(kws); }
        folded.push(crate::data::projects::repo_name(&s(&out[k]["name"]), &s(&out[k]["path"])));
        out.remove(i);
    }
    doc["repos"] = Value::Array(out);
    run.touch(rel);
    let sum = run.t(format!("{moving} 个登记的本地仓库（repos.json）改到「{into}」"), format!("{moving} registered local repository(ies) in repos.json move to '{into}'"));
    run.act("repos", sum, vec![rel.into()]);
    if !folded.is_empty() {
        let note = run.t(format!("「{into}」已登记的仓库（{}）保留「{into}」的设置，只并入关键词", folded.join("、")), format!("repositories '{into}' already registers ({}) keep its settings; only keywords are merged", folded.join(", ")));
        run.notices.push(note);
    }
    if run.live { run.write_json(rel, &doc)?; }
    Ok(())
}

pub(super) fn step_todos(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    let (src_rel, dst_rel) = (format!("todos/{from}.md"), format!("todos/{into}.md"));
    let src = util::read_text(&run.path(&src_rel))?;
    if !run.path(&src_rel).is_file() { return Ok(()); }
    let todos = todos::Todos::new(run.root);
    let dst = match util::read_text(&run.path(&dst_rel))? { t if t.trim().is_empty() => todos.template(&into)?, t => t };
    let m = todos::merge_into(&from, &src, &into, &dst, run.ctx.tag.as_deref(), run.locale)?;
    if !m.already.is_empty() && !run.tolerant {
        let r = run.t(format!("待办 id 冲突（{}）：「{into}」已有同 id 的待办", m.already.join(", ")), format!("todo id collision ({}): '{into}' already has todos with these ids", m.already.join(", ")));
        run.refusals.push(r);
        return Ok(());
    }
    run.touch(src_rel.clone());
    run.touch(dst_rel.clone());
    let tag = run.ctx.tag.as_ref().map(|t| format!(" #{t}")).unwrap_or_default();
    let s = run.t(format!("{} 条待办并入 {dst_rel}（id 不变；{} 条未完成，{} 条加标签{tag}）", m.moved_ids.len(), m.open, m.tagged),
        format!("{} todo(s) join {dst_rel} (ids unchanged; {} open, {} tagged{tag})", m.moved_ids.len(), m.open, m.tagged));
    run.act("todos", s, vec![src_rel.clone(), dst_rel.clone()]);
    if run.live {
        if m.text != dst || !run.path(&dst_rel).is_file() { util::atomic_write(&run.path(&dst_rel), m.text.as_bytes())?; }
        fs::remove_file(run.path(&src_rel)).map_err(|e| format!("remove {src_rel}: {e}"))?;
    }
    Ok(())
}

pub(super) fn step_todo_archives(run: &mut Run) -> util::Result<()> {
    let from = run.ctx.from.clone();
    let re = format!(r"^{}-\d{{4}}-\d{{2}}\.md$", fancy_regex::escape(&from));
    let re = fancy_regex::Regex::new(&re).map_err(|e| e.to_string())?;
    let mut hits = vec![];
    for e in fs::read_dir(run.path("todos/archive")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if re.is_match(&name).unwrap_or(false) { hits.push(name); }
    }
    hits.sort();
    if hits.is_empty() { return Ok(()); }
    let mut paths = vec![];
    for name in &hits {
        let month = &name[from.len() + 1..];
        let (src, dst) = (format!("todos/archive/{name}"), format!("todos/archive/{}-{month}", run.ctx.into));
        run.touch(src.clone());
        run.touch(dst.clone());
        paths.push(format!("{src} → {dst}"));
        if !run.live { continue; }
        let (sp, dp) = (run.path(&src), run.path(&dst));
        if !dp.is_file() { fs::rename(&sp, &dp).map_err(|e| e.to_string())?; continue; }
        let body: String = util::read_text(&sp)?.lines().skip_while(|l| l.starts_with("# ") || l.trim().is_empty()).collect::<Vec<_>>().join("\n");
        let mut cur = util::read_text(&dp)?;
        if !body.trim().is_empty() && !cur.trim_end().ends_with(body.trim_end()) {
            if !cur.ends_with('\n') { cur.push('\n'); }
            cur.push_str(&format!("{}\n", body.trim_end()));
            util::atomic_write(&dp, cur.as_bytes())?;
        }
        fs::remove_file(&sp).map_err(|e| e.to_string())?;
    }
    let s = run.t(format!("{} 个待办归档月份并入「{}」", hits.len(), run.ctx.into), format!("{} todo archive month(s) join '{}'", hits.len(), run.ctx.into));
    run.act("todo_archives", s, paths);
    Ok(())
}

pub(super) fn step_memory(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    let rels = memory::domain_memory_rels(&from);
    if !rels.iter().any(|r| fs::symlink_metadata(run.path(r)).is_ok()) { return Ok(()); }
    if run.probe {
        // An empty skeleton is not memory; any fact, archived line or entity page is.
        for r in &rels { run.touch(r.clone()); }
        if memory::domain_has_memory(run.root, &from) {
            let s = run.t(format!("工作区记忆（{}）", rels[0]), format!("workspace memory ({})", rels[0]));
            run.act("memory", s, rels.to_vec());
        }
        return Ok(());
    }
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let root = run.root;
    let plan = if run.ctx.into_pool { memory::plan_domain_into_global(root, &from, &today)? } else { memory::plan_domain_into_domain(root, &from, &into)? };
    for r in &rels { run.touch(r.clone()); }
    for c in &plan.changes { run.touch(c.rel.clone()); }
    let target = if run.ctx.into_pool { run.t("通用个人记忆层".into(), "the global memory layer".into()) } else { memory::domain_memory_rels(&into)[0].clone() };
    let s = run.t(format!("记忆迁入{target}：{} 条（跳过重复 {}），新建实体页 {}，合并实体页 {}", plan.moved, plan.duplicates, plan.pages_created.len(), plan.pages_merged.len()),
        format!("memory joins {target}: {} line(s) (skipping {} duplicate(s)), {} new page(s), {} merged page(s)", plan.moved, plan.duplicates, plan.pages_created.len(), plan.pages_merged.len()));
    run.act("memory", s, plan.changes.iter().map(|c| c.rel.clone()).collect());
    if !run.live { return Ok(()); }
    if !plan.is_empty() { memory::apply_pool_merge(root, &plan, &run.ctx.stamp)?; }
    // Anything still left under the source's memory paths (e.g. a page file with an invalid name) is preserved in the
    // archive, never dropped.
    for r in rels {
        let p = run.path(&r);
        let mut left = vec![];
        files_under(&p, &mut left);
        for f in left { archive_path(run, &f)?; }
        if util::real_dir(&p) { let _ = fs::remove_dir_all(&p); }
    }
    Ok(())
}

pub(super) fn step_state_dirs(run: &mut Run) -> util::Result<()> {
    let (from, into) = (run.ctx.from.clone(), run.ctx.into.clone());
    for dir in STATE_DIRS {
        let (src, dst) = (run.path(&format!("state/{dir}/{from}")), run.path(&format!("state/{dir}/{into}")));
        if run.probe {
            // Only records count; the directory itself and its bookkeeping files are not use of the workspace.
            let mut files = vec![];
            files_under(&src, &mut files);
            run.touch(format!("state/{dir}/{from}"));
            let records = files.iter().filter(|f| !bookkeeping(f)).count();
            if records > 0 {
                let s = run.t(format!("state/{dir}/{from} 中的 {records} 条记录"), format!("{records} record(s) in state/{dir}/{from}"));
                run.act("state_dirs", s, vec![format!("state/{dir}/{from}")]);
            }
            continue;
        }
        if util::real_dir(&src) {
            let mut conflicts = vec![];
            move_merge(&src, &dst, false, &mut conflicts)?;
            // OS junk, lock files and identical files are dropped from the source; only records collide.
            let (fixed, records): (Vec<_>, Vec<_>) = conflicts.into_iter().partition(|(a, b)| same_or_junk(a, b));
            if !records.is_empty() && !run.tolerant {
                let names: Vec<String> = records.iter().take(3).map(|(a, _)| rel_of(run.root, a)).collect();
                let r = run.t(format!("state/{dir} 中有同名记录：{}", names.join("、")), format!("state/{dir} holds records with the same names: {}", names.join(", ")));
                run.refusals.push(r);
                continue;
            }
            let mut files = vec![];
            files_under(&src, &mut files);
            run.touch(format!("state/{dir}/{from}"));
            for (_, b) in &fixed { run.touch(rel_of(run.root, b)); }
            let s = run.t(format!("state/{dir}/{from} 的 {} 个文件移到 state/{dir}/{into}（{} 个重复或系统文件不移动）", files.len(), fixed.len()),
                format!("move {} file(s) of state/{dir}/{from} to state/{dir}/{into} ({} duplicate or system file(s) not moved)", files.len(), fixed.len()));
            run.act("state_dirs", s, vec![format!("state/{dir}/{from}")]);
            if run.live {
                let mut conflicts = vec![];
                move_merge(&src, &dst, true, &mut conflicts)?;
                for (a, b) in conflicts {
                    if same_or_junk(&a, &b) { fs::remove_file(&a).map_err(|e| format!("remove {}: {e}", a.display()))?; } else { archive_path(run, &a)?; }
                }
                if util::real_dir(&src) { let _ = fs::remove_dir_all(&src); }
            }
        }
        // Records inside (and the target's own records pointing into moved folders) still name the source.
        rewrite_records(run, &src, &dst)?;
    }
    if run.live { rehash_proposals(run)?; }
    Ok(())
}

/// Same-named files with nothing to merge: OS junk, lock files, or the same bytes on both sides (e.g. one message's
/// attachment saved in both domains). The target's stays, the source's is dropped (backed up).
fn same_or_junk(src: &Path, dst: &Path) -> bool {
    let len = |p: &Path| fs::metadata(p).ok().map(|m| m.len());
    src.is_file() && dst.is_file()
        && (os_junk_or_lock(&src.file_name().unwrap_or_default().to_string_lossy()) || (len(src).is_some() && len(src) == len(dst) && fs::read(src).ok() == fs::read(dst).ok()))
}

/// OS junk (`.DS_Store`, `Thumbs.db`, `._*`) and lock files: never data of their own.
fn os_junk_or_lock(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini") || name.starts_with("._") || name.ends_with(".lock")
}

/// Files a [`references`] probe ignores: OS junk and locks.
fn bookkeeping(f: &Path) -> bool {
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    os_junk_or_lock(&name)
}

/// A card's content hash covers its domain and directory: re-derive it for moved cards whose hash was valid.
fn rehash_proposals(run: &Run) -> util::Result<()> {
    for p in json_files(&run.path(&format!("state/proposals/{}", run.ctx.into))) {
        let Ok(Some(mut doc)) = util::read_json_opt(&p) else { continue };
        if !run.ctx.valid_cards.contains(&s(&doc["id"])) || s(&doc["domain"]) != run.ctx.into { continue; }
        let Ok(payload) = serde_json::from_value::<crate::data::records::card::SessionProposalPayload>(doc["payload"].clone()) else { continue };
        let hash = crate::work::proposals::compute_content_hash(&run.ctx.into, &payload);
        if s(&doc["content_hash"]) == hash { continue; }
        doc["content_hash"] = json!(hash);
        util::write_json(&p, &doc)?;
    }
    Ok(())
}

/// Task-session directories (`<state dir>/session-workspaces/<domain>/<card>/`, outside the data root in production):
/// every caller derives a card's directory from its domain, so this root's card directories move with the cards. The
/// `<from>/` parent is shared by every data root on the machine: only the directories listed in the plan move, nothing
/// else there is touched, and `<from>/` is removed only when it ends up empty. Pure renames (not copied to the backup);
/// recorded paths in cards, runner sessions and chats are rewritten by the record steps.
pub(super) fn step_session_workspaces(run: &mut Run) -> util::Result<()> {
    let base = crate::data::projects::workspace_root(run.root);
    let (src, dst) = (base.join(&run.ctx.from), base.join(&run.ctx.into));
    if !run.ctx.legacy_scratch.is_empty() {
        let n = run.t(format!("{} 张卡片指向旧的共享临时目录 {}，保持不变", run.ctx.legacy_scratch.len(), src.display()),
            format!("{} card(s) point at the legacy shared scratch dir {}; left as they are", run.ctx.legacy_scratch.len(), src.display()));
        run.notices.push(n);
    }
    let names: Vec<String> = run.ctx.card_dirs.iter().filter(|n| util::real_dir(&src.join(n))).cloned().collect();
    if names.is_empty() { return Ok(()); }
    let conflicts: Vec<&String> = names.iter().filter(|n| fs::symlink_metadata(dst.join(n)).is_ok()).collect();
    if !conflicts.is_empty() {
        if run.tolerant { return Err(format!("task-session directory conflict: {}", dst.join(conflicts[0]).display())); }
        let list: Vec<&str> = conflicts.iter().take(3).map(|n| n.as_str()).collect();
        let r = run.t(format!("任务会话目录同名：{}", list.join("、")), format!("task-session directories with the same names: {}", list.join(", ")));
        run.refusals.push(r);
        return Ok(());
    }
    let s = run.t(format!("{} 个任务会话目录移到 {}（改名，不复制到备份）", names.len(), dst.display()), format!("move {} task-session director(ies) to {} (renamed, not copied to the backup)", names.len(), dst.display()));
    run.act("session_workspaces", s, names.clone());
    let note = run.t("「发回返工」续接合并前的任务会话时，部分 CLI（按工作目录保存会话）会开新会话".into(),
        "sending a pre-merge task session back for rework may start a fresh CLI session (some CLIs key sessions by working directory)".into());
    run.notices.push(note);
    if run.live {
        fs::create_dir_all(&dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
        for n in &names { fs::rename(src.join(n), dst.join(n)).map_err(|e| format!("move {}: {e}", src.join(n).display()))?; }
        // Never remove_dir_all: other data roots may own entries here.
        let _ = fs::remove_dir(&src);
    }
    Ok(())
}

pub(super) fn step_session_queues(run: &mut Run) -> util::Result<()> {
    let dir = run.path("state/sessions/queues");
    let mut moves = vec![];
    for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((kind, dom, rest)) = Scope::split_stem(&name) else { continue };
        if !run.is_from(dom) { continue; }
        moves.push((name.clone(), format!("{kind}__{}__{rest}", run.ctx.into)));
    }
    if moves.is_empty() { return Ok(()); }
    for (a, b) in &moves {
        if dir.join(b).exists() && !run.tolerant {
            let r = run.t(format!("待办会话队列文件冲突：{b}"), format!("todo session queue file conflict: {b}"));
            run.refusals.push(r);
        }
        run.touch(format!("state/sessions/queues/{a}"));
    }
    let s = run.t(format!("{} 个待办会话队列文件改名到「{}」", moves.len(), run.ctx.into), format!("rename {} todo session queue file(s) to '{}'", moves.len(), run.ctx.into));
    run.act("session_queues", s, moves.iter().map(|(a, b)| format!("{a} → {b}")).collect());
    if !run.live { return Ok(()); }
    for (a, b) in moves {
        if b.ends_with(".lock") { let _ = fs::remove_file(dir.join(&a)); continue; }
        fs::rename(dir.join(&a), dir.join(&b)).map_err(|e| e.to_string())?;
        if b.ends_with(".json") && let Ok(Some(mut v)) = util::read_json_opt(&dir.join(&b)) && run.rewrite_values(&mut v) > 0 { util::write_json(&dir.join(&b), &v)?; }
    }
    Ok(())
}

/// Top-level `state/*.json` stores, per-record directories and conversations ([`sessions`]): `domain` values rewritten;
/// maps keyed by domain (dream cursors, coalescing state) re-keyed.
pub(super) fn step_state_records(run: &mut Run) -> util::Result<()> {
    // The one store here that zeno-server may be writing with no work of this workspace in flight.
    let _scheduled = if run.live { Some(Lock::acquire(run.root, scheduled_tasks::LOCK)?) } else { None };
    let mut files: Vec<PathBuf> = json_files(&run.path("state"));
    for d in ["state/chat_queue", "state/chat_pending", "state/memory", "state/evolution"] { files.extend(json_files(&run.path(d))); }
    // Task groups of every store domain (`all/` = cross-workspace; another workspace's group may link a todo of `from`).
    for e in fs::read_dir(run.path("state/task_groups")).into_iter().flatten().flatten() { files.extend(json_files(&e.path())); }
    let keyed = ["state/memory/dream_cursor.json", "state/memory/habits_cursor.json", "state/memory/habits.json", "state/notes_export.json"];
    let keyed_ptr = [("state/brain_state.json", "/last_run_by_domain"), ("state/brain_state.json", "/last_event_id_by_domain")];
    let mut changed = vec![];
    for f in files.iter().filter(|f| f.is_file()) {
        let rel = rel_of(run.root, f);
        let Ok(Some(mut v)) = util::read_json_opt(f) else { continue };
        let mut n = run.rewrite_values(&mut v);
        // Per-domain cursors (dreaming, patrol, notes export) are bookkeeping, not use of the workspace.
        if !run.probe {
            if keyed.contains(&rel.as_str()) && let Some(o) = v.as_object_mut() { n += run.rename_keys(o); }
            for (r, ptr) in keyed_ptr { if r == rel && let Some(o) = v.pointer_mut(ptr).and_then(Value::as_object_mut) { n += run.rename_keys(o); } }
        }
        if rel == "state/merge_hints.json" { n += rekey_prefixed(run, &mut v); }
        if n == 0 { continue; }
        run.touch(rel.clone());
        changed.push(rel);
        if run.live { util::write_json(f, &v)?; }
    }
    changed.extend(sessions::rewrite(run)?);
    if !changed.is_empty() {
        let s = run.t(format!("改写 {} 处状态记录中的工作区引用（对话、任务会话、队列、游标…）", changed.len()), format!("rewrite workspace references in {} state record(s) (chats, task sessions, queues, cursors…)", changed.len()));
        run.act("state_records", s, changed);
    }
    Ok(())
}

/// `state/merge_hints.json` keys sessions as `<domain>/<card>`.
fn rekey_prefixed(run: &Run, v: &mut Value) -> usize {
    let mut n = 0;
    match v {
        Value::Object(o) => {
            let keys: Vec<String> = o.keys().filter(|k| k.split_once('/').is_some_and(|(d, _)| run.is_from(d))).cloned().collect();
            for k in keys {
                let val = o.shift_remove(&k).unwrap();
                let nk = format!("{}/{}", run.ctx.into, k.split_once('/').unwrap().1);
                if !o.contains_key(&nk) { o.insert(nk, val); }
                n += 1;
            }
            for (_, x) in o.iter_mut() { n += rekey_prefixed(run, x); }
        }
        Value::Array(a) => for x in a { n += rekey_prefixed(run, x); },
        _ => {}
    }
    n
}

pub(super) fn step_views(run: &mut Run) -> util::Result<()> {
    let rel = format!("state/views/{}", run.ctx.from);
    if fs::symlink_metadata(run.path(&rel)).is_err() { return Ok(()); }
    let s = run.t(format!("删除临时视图 {rel}"), format!("delete the temporary views {rel}"));
    run.act("views", s, vec![rel.clone()]);
    // Views hold only symlinks into the data root: nothing to back up.
    if run.live { crate::base::platform::remove_view_dir(&run.path(&rel)).map_err(|e| e.to_string())?; }
    Ok(())
}

pub(super) fn step_domains(run: &mut Run) -> util::Result<()> {
    run.touch("config/domains.json");
    let s = run.t(format!("从 domains.json 移除「{}」，其写法（{}）成为「{}」的别名", run.ctx.from, run.ctx.aliases.join("、"), run.ctx.into),
        format!("remove '{}' from domains.json; its spellings ({}) become aliases of '{}'", run.ctx.from, run.ctx.aliases.join(", "), run.ctx.into));
    run.act("domains", s, vec!["config/domains.json".into()]);
    let n = run.t("已打开的 MCP / AI 会话需新开会话才能看到新的空间列表".into(), "open MCP / AI sessions see the new space list only in a new session".into());
    run.notices.push(n);
    // Background processes resolve the registry per run (event router) or poll it (feishu-events): a run already in
    // progress can still write the old workspace's files.
    let n = run.t("命令行合并前请先退出 Zeno（或停止其后台服务）；控制台合并后请重启后台服务，避免仍按旧空间列表运行的进程再写回旧工作区".into(),
        "quit Zeno (or stop its background services) before a CLI merge; after a console merge restart the background services, so no process still running on the old space list writes the old workspace again".into());
    run.notices.push(n);
    if !run.live { return Ok(()); }
    // Transform the current file (a resumed merge keeps edits made since the plan): drop `from`, add the aliases.
    let mut doc = run.read_json("config/domains.json")?.unwrap_or_else(|| run.ctx.old_domains.clone());
    let Some(list) = doc["domains"].as_array_mut() else { return Err("config/domains.json: `domains` missing".into()) };
    list.retain(|d| d["id"] != json!(run.ctx.from));
    let target = list.iter_mut().find(|d| d["id"] == json!(run.ctx.into)).ok_or_else(|| format!("config/domains.json: '{}' missing", run.ctx.into))?;
    let mut aliases = target["aliases"].as_array().cloned().unwrap_or_default();
    for a in &run.ctx.aliases { if !aliases.iter().any(|x| x.as_str().is_some_and(|x| norm(x) == norm(a))) { aliases.push(json!(a)); } }
    target["aliases"] = Value::Array(aliases);
    Domains::parse(&doc).map_err(|e| format!("config/domains.json: {e}"))?;
    run.write_json("config/domains.json", &doc)?;
    Ok(())
}

pub(super) fn step_search_index(run: &mut Run) -> util::Result<()> {
    if !run.live { return Ok(()); }
    if let Err(e) = crate::knowledge::search::sync_index(run.root) {
        let n = run.t(format!("检索索引稍后自动重建（{e}）"), format!("the search index will be rebuilt later ({e})"));
        run.notices.push(n);
    }
    Ok(())
}
