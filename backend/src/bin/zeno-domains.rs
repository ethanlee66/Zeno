use clap::{Parser, Subcommand};
use std::path::PathBuf;
use zeno::{domain_map, domain_merge::{self, MergeArgs, TagChoice}};

#[derive(Parser)]
#[command(about = "Print the current domain map, or merge a workspace into another space")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root(), global = true)]
    root: PathBuf,
    #[arg(long, global = true)] json: bool,
    #[command(subcommand)] cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Merge workspace <from> into <into> (default: the default space). Dry run unless --apply. Rerunning after an
    /// interruption resumes the unfinished merge; --abandon gives it up instead.
    Merge {
        #[arg(long)] from: String,
        #[arg(long)] into: Option<String>,
        /// Tag added to moved open todos (default: the workspace label as #tag).
        #[arg(long, conflicts_with = "no_tag")] tag: Option<String>,
        /// Do not tag moved todos.
        #[arg(long)] no_tag: bool,
        /// Required to merge an `isolation: strict` workspace (its data becomes visible to the default space).
        #[arg(long)] allow_strict: bool,
        /// Write the changes (after backing up every touched file).
        #[arg(long)] apply: bool,
        /// Give up the unfinished merge of <from> so it is never resumed (its journal is kept; nothing is rolled back:
        /// restore the backup's files/ first if needed).
        #[arg(long, conflicts_with_all = ["into", "tag", "no_tag", "allow_strict", "apply"])] abandon: bool,
    },
}

fn render_plan(p: &domain_merge::MergePlan, apply: bool, en: bool) -> String {
    let t = |zh: &'static str, e: &'static str| if en { e } else { zh };
    let mut out = format!("{} {} ({}) → {} ({}){}\n", t("合并", "merge"), p.from, p.from_label, p.into, p.into_label, if p.resume { t("（续完未完成的合并）", " [resume]") } else { "" });
    for a in &p.actions {
        out.push_str(&format!("  [{}] {}\n", a.step, a.summary));
        for path in a.paths.iter().take(8) { out.push_str(&format!("      {path}\n")); }
        if a.paths.len() > 8 { out.push_str(&format!("      … +{}\n", a.paths.len() - 8)); }
    }
    if !p.visibility.is_empty() {
        out.push_str(t("合并后可见：\n", "visible after the merge:\n"));
        for v in &p.visibility { out.push_str(&format!("  - {v}\n")); }
    }
    for n in &p.notices { out.push_str(&format!("{}{n}\n", t("注意：", "note: "))); }
    if !apply { out.push_str(t("（预演：未写入任何文件；确认后加 --apply 执行）\n", "(dry run: nothing written; add --apply to merge)\n")); }
    out
}

fn main() {
    let a = Args::parse();
    let Some(Cmd::Merge { from, into, tag, no_tag, allow_strict, apply, abandon }) = a.cmd else {
        let result = if a.json {
            domain_map::build(&a.root).map(|v| serde_json::to_string_pretty(&v).unwrap())
        } else {
            domain_map::render(&a.root)
        };
        match result {
            Ok(text) => println!("{text}"),
            Err(e) => { eprintln!("zeno-domains: {e}"); std::process::exit(2); }
        }
        return;
    };
    let tag = if no_tag { TagChoice::None } else { tag.map_or(TagChoice::Default, TagChoice::Label) };
    let args = MergeArgs { from, into, tag, allow_strict };
    let en = zeno::runtime::locale(&a.root) == zeno::i18n::Locale::En;
    let res = if abandon {
        domain_merge::abandon(&a.root, &args.from).map(|r| {
            let text = if en {
                format!("abandoned the unfinished merge {} → {} (steps done: {}); journal kept in {}. Nothing was rolled back: restore files from its files/ folder if needed.\n", r.from, r.into, r.steps_done.join(", "), r.backup)
            } else {
                format!("已放弃未完成的合并 {} → {}（已完成步骤：{}），日志保留在 {}。已完成的步骤不会撤销：如需恢复，请从其中的 files/ 目录还原。\n", r.from, r.into, r.steps_done.join("、"), r.backup)
            };
            (serde_json::to_value(&r).unwrap(), text)
        })
    } else if apply {
        domain_merge::apply(&a.root, &args).map(|r| {
            let text = format!("{}{}{}\n", render_plan(&r.plan, true, en), if en { "backup: " } else { "备份：" }, r.backup);
            (serde_json::to_value(&r).unwrap(), text)
        })
    } else {
        domain_merge::plan(&a.root, &args).map(|p| (serde_json::to_value(&p).unwrap(), render_plan(&p, false, en)))
    };
    match res {
        Ok((json, text)) => if a.json { println!("{}", serde_json::to_string_pretty(&serde_json::json!({"ok": true, "result": json})).unwrap()) } else { print!("{text}") },
        Err(e) => {
            if a.json { println!("{}", serde_json::to_string_pretty(&serde_json::json!({"ok": false, "error": e})).unwrap()); }
            else {
                eprintln!("zeno-domains merge: {}", e.message);
                for r in &e.reasons { eprintln!("  - {r}"); }
                for v in &e.visibility { eprintln!("  {} {v}", if en { "visible:" } else { "可见：" }); }
            }
            std::process::exit(if e.code == "write_failed" { 1 } else { 2 });
        }
    }
}
