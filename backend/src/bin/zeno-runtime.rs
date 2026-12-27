use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use zeno::{bindings_migration, brain::memory_eval, dispatch_migration, evolution, memory, root_init, runtime, session_store, sources, sources_migration, todo_ids_migration, todos::Todos, util::{self, Result}, wechat_policy};

#[derive(Parser)]
#[command(about = "Runtime settings and launchd definition generator")]
struct Args {
    #[arg(long, global = true, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())]
    root: PathBuf,
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    LaunchdPrefix,
    ExtraPath,
    /// Idempotently set up a data root: skeleton dirs, starter files (only if absent) and the managed agent manuals.
    /// Does not create config/domains.json (the root runs on the built-in `personal` domain until the owner adds domains).
    InitRoot {
        /// Agent manual / console language to persist in config/runtime.json: en or zh-CN.
        #[arg(long)] locale: Option<String>,
    },
    GenerateLaunchd { #[arg(long)] code_dir: PathBuf, #[arg(long)] output: PathBuf },
    /// One-shot memory v2 migration: prints a diff (default `--dry-run`); `--apply` backs up then writes.
    MemoryMigrate {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Merge the default pool's legacy domain memory file (with its entity pages and archive) into the global layer
    /// (the global memory file and global people / project pages). Prints the plan (default `--dry-run`); `--apply`
    /// backs up to state/backups/memory-merge-pool-<time>/ then writes and removes the legacy files. A line naming one
    /// strict workspace moves to that workspace's memory; one naming several is archived (global archive). Pending
    /// proposals for the pool's old domain memory become global `memory` proposals. zeno-server also does this
    /// automatically at start.
    MemoryMergePool {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Migrate config/sources.json from the old `domains` layout to `connections` (ids, snapshot dirs, sync cursors and
    /// credential names unchanged). Prints the plan (default `--dry-run`, never a config value); `--apply` backs up
    /// to state/backups/sources-v2-<time>/ then writes. zeno-server also does this automatically at start.
    MigrateSources {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Move the WeChat privacy rules to config/wechat_policy.json and drop `wechat.wxvault3` from config/sources.json. Prints
    /// the plan (default `--dry-run`, never a chat name); `--apply` backs up to state/backups/wechat-policy-<time>/ then
    /// writes. zeno-server also does this automatically at start.
    MigrateWechatPolicy {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Migrate config/projects.yaml to config/repos.json, and `feishu_streams` of config/events.json to the Feishu
    /// connections in config/sources.json. Prints the plan (default `--dry-run`, never a path or profile); `--apply`
    /// backs up to state/backups/ then writes. zeno-server also does this automatically at start.
    MigrateBindings {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Pin the pre-`#tag` id of todos whose id changed when `#tag` labels arrived (tag-like text such as `#fff` used to
    /// be part of the id hash): appends `id:<old>` to each such task line whose old id is still referenced under state/
    /// and whose current id is not. Prints the plan (default `--dry-run`, counts and ids only); `--apply` backs up to
    /// state/backups/todo-ids-pin-<time>/ then writes. zeno-server also does this automatically at start.
    TodoIdsPin {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Retire task cards, task groups and full-auto mode: cards never started expire, unfinished groups are cancelled,
    /// `auto_mode` limits move to `coding_loop.queue`, running sessions keep reporting to their chat. Prints the plan
    /// (default `--dry-run`, counts only); `--apply` backs up to state/backups/dispatch-<time>/ then writes. zeno-server
    /// also does this automatically at start.
    DispatchMigrate {
        #[arg(long, conflicts_with = "apply")] dry_run: bool,
        #[arg(long)] apply: bool,
    },
    /// Write conversations out of the database (state/zeno.db). `--id` prints one chat or task session as JSON, or writes
    /// it to the new file `--to`. `--legacy --to <dir>` writes all of them as the files older versions read, into a new
    /// or empty folder outside the data folder: only needed to go back to such a version (docs/MIGRATING.md).
    SessionsExport {
        #[arg(long, required_unless_present = "legacy", conflicts_with = "legacy")] id: Option<String>,
        #[arg(long, requires = "to")] legacy: bool,
        #[arg(long)] to: Option<PathBuf>,
    },
    /// Offline memory evaluation (§9.1): replays past single-domain triage batches with no / current / dreamed memory.
    /// `--dry-run` prints fixture stats and prompt sizes without calling the model or writing files.
    MemoryEval {
        #[arg(long, default_value_t = 10)] samples: usize,
        #[arg(long)] domain: Option<String>,
        #[arg(long, default_value = "none,current,dreamed")] variants: String,
        #[arg(long)] refresh: bool,
        #[arg(long)] dry_run: bool,
    },
}
fn string(raw: impl AsRef<str>) -> String {
    format!("<string>{}</string>", html_escape::encode_text(raw.as_ref()))
}
fn generate(root: &Path, code: &Path, output: &Path) -> Result<()> {
    let prefix = runtime::prefix(root);
    if !prefix.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) {
        return Err("launchd prefix may contain only letters, digits, dot, dash and underscore".into());
    }
    let (cfg, _) = sources::load(root, &Todos::new(root).registry()?)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let bin = exe.parent().ok_or("missing runtime binary directory")?;
    let env = format!(
        "<key>EnvironmentVariables</key><dict><key>PATH</key>{}<key>LARK_CLI_NO_PROXY_WARN</key><string>1</string><key>ZENO_ROOT</key>{}</dict>",
        string(runtime::child_path(root)), string(root.to_string_lossy())
    );
    let state = root.join("state");
    for (suffix, mode, log) in [
        ("watch", "tick --wechat-changed", "watch"), ("feishu-events", "feishu-stream", "feishu"), ("wecom-events", "wecom-stream", "wecom"),
        ("catchup", "catchup", "catchup"), ("prescreen", "tick", "prescreen"), ("web", "", "web"),
    ] {
        let mut args = vec![bin.join(if mode.is_empty() { "zeno-server" } else { "zeno-event-router" }).to_string_lossy().into_owned()];
        if mode.is_empty() {
            args.extend(["--host".into(), "127.0.0.1".into(), "--port".into(), "3721".into(), "--web-dist".into(), code.join("web/dist").to_string_lossy().into_owned()]);
        } else {
            args.push("--mode".into());
            args.extend(mode.split(' ').map(String::from));
        }
        let schedule = match suffix {
            "watch" => format!("<key>WatchPaths</key><array>{}</array><key>ThrottleInterval</key><integer>5</integer>", string(root.join(cfg["wechat"]["queue_dir"].as_str().unwrap_or("inbox/wechat/queue")).to_string_lossy())),
            "catchup" => format!("<key>StartCalendarInterval</key><array>{}</array>", [12, 18].into_iter().flat_map(|h| (1..=5).map(move |d| format!("<dict><key>Weekday</key><integer>{d}</integer><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>30</integer></dict>"))).collect::<String>()),
            "prescreen" => "<key>StartInterval</key><integer>60</integer>".into(),
            _ => format!("<key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>{}</integer>", if suffix == "web" { 5 } else { 10 }),
        };
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key>{}<key>ProgramArguments</key><array>{}</array>{schedule}{env}<key>StandardOutPath</key>{}<key>StandardErrorPath</key>{}</dict></plist>\n",
            string(format!("{prefix}.{suffix}")),
            args.iter().map(string).collect::<String>(),
            string(state.join(format!("launchd-{log}.out.log")).to_string_lossy()),
            string(state.join(format!("launchd-{log}.err.log")).to_string_lossy())
        );
        let path = output.join(format!("{prefix}.{suffix}.plist"));
        util::atomic_write(&path, body.as_bytes())?;
        println!("{}", path.display());
    }
    Ok(())
}
/// Pool memory migration by hand (also run at `zeno-server` start): legacy files, then pending proposals naming them.
fn memory_merge_pool(root: &Path, apply: bool) -> Result<()> {
    print!("{}", memory::merge_pool(root, apply)?);
    let ids = evolution::retarget_pool_memory_proposals(root, apply)?;
    if !ids.is_empty() {
        println!("{} 个待审批的主池旧记忆提案{}改为全局 memory 提案：{}", ids.len(), if apply { "已" } else { "将" }, ids.join(", "));
    }
    Ok(())
}

fn sessions_export(root: &Path, id: Option<&str>, to: Option<&Path>) -> Result<()> {
    let out = match (id, to) {
        (Some(id), _) => session_store::export::show(root, id, to)?,
        (None, Some(dir)) => session_store::export::legacy(root, dir)?,
        (None, None) => return Err("--to is required".into()),
    };
    println!("{out}");
    Ok(())
}

fn init_root(root: &Path, locale: Option<&str>) -> Result<()> {
    let locale = locale.map(|raw| zeno::i18n::Locale::parse(raw).filter(|_| matches!(raw.trim(), "en" | "zh-CN")).ok_or_else(|| format!("--locale must be en or zh-CN, got {raw}"))).transpose()?;
    println!("{}", root_init::init_root(root, locale)?);
    Ok(())
}
fn main() {
    let args = Args::parse();
    let result = match args.command {
        Action::LaunchdPrefix => { println!("{}", runtime::prefix(&args.root)); Ok(()) }
        Action::ExtraPath => { println!("{}", runtime::child_path(&args.root)); Ok(()) }
        Action::InitRoot { locale } => init_root(&args.root, locale.as_deref()),
        Action::GenerateLaunchd { code_dir, output } => generate(&args.root, &code_dir, &output),
        Action::MemoryMigrate { apply, .. } => memory::migrate(&args.root, apply).map(|out| print!("{out}")),
        Action::MemoryMergePool { apply, .. } => memory_merge_pool(&args.root, apply),
        Action::MigrateSources { apply, .. } => sources_migration::run(&args.root, apply).map(|out| print!("{out}")),
        Action::MigrateWechatPolicy { apply, .. } => wechat_policy::migration::run(&args.root, apply).map(|out| print!("{out}")),
        Action::MigrateBindings { apply, .. } => bindings_migration::run(&args.root, apply).map(|out| print!("{out}")),
        Action::TodoIdsPin { apply, .. } => todo_ids_migration::run(&args.root, apply).map(|out| print!("{out}")),
        Action::DispatchMigrate { apply, .. } => dispatch_migration::run(&args.root, apply).map(|out| print!("{out}")),
        // `legacy` is implied by the missing `id`.
        Action::SessionsExport { id, to, .. } => sessions_export(&args.root, id.as_deref(), to.as_deref()),
        Action::MemoryEval { samples, domain, variants, refresh, dry_run } => memory_eval::parse_variants(&variants)
            .and_then(|variants| memory_eval::run(&args.root, &memory_eval::Options { samples, domain, variants, refresh, dry_run }))
            .map(|out| print!("{out}")),
    };
    if let Err(e) = result {
        eprintln!("zeno-runtime: {e}");
        std::process::exit(2);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn memory_eval_cli_parses_and_dry_runs() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "personal", "is_default": true}]})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "memory-eval", "--dry-run", "--samples", "3", "--variants", "none,current"]).unwrap();
        let Action::MemoryEval { samples, domain, variants, refresh, dry_run } = args.command else { panic!("memory-eval") };
        assert!(samples == 3 && domain.is_none() && !refresh && dry_run);
        let opts = memory_eval::Options { samples, domain, variants: memory_eval::parse_variants(&variants).unwrap(), refresh, dry_run };
        let out = memory_eval::run(&args.root, &opts).unwrap();
        assert!(out.contains("dry-run") && out.contains("本次样本 0"), "{out}");
        assert!(!root.path().join("state").exists(), "dry-run writes nothing");
        let Action::MemoryEval { samples, variants, .. } = Args::try_parse_from(["zeno-runtime", "memory-eval"]).unwrap().command else { panic!() };
        assert_eq!((samples, variants.as_str()), (10, "none,current,dreamed"));
    }
    #[test]
    fn migrate_sources_cli_dry_runs_by_default() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/sources.json"), &json!({"domains": {"personal": {"github": {"enabled": true, "token": "fake"}}}})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "migrate-sources"]).unwrap();
        let Action::MigrateSources { apply, .. } = args.command else { panic!("migrate-sources") };
        let out = sources_migration::run(&args.root, apply).unwrap();
        assert!(!apply && out.contains("personal-github") && !out.contains("fake"), "{out}");
        assert!(util::read_json(&root.path().join("config/sources.json")).get("domains").is_some());
        assert!(Args::try_parse_from(["zeno-runtime", "migrate-sources", "--dry-run", "--apply"]).is_err());
    }
    #[test]
    fn migrate_wechat_policy_cli_dry_runs_by_default() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/wxvault3.json"), &json!({"deny_chats": ["Hidden circle"]})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "migrate-wechat-policy"]).unwrap();
        let Action::MigrateWechatPolicy { apply, .. } = args.command else { panic!("migrate-wechat-policy") };
        let out = wechat_policy::migration::run(&args.root, apply).unwrap();
        assert!(!apply && out.contains("预演") && !out.contains("Hidden"), "{out}");
        assert!(root.path().join("config/wxvault3.json").is_file() && !root.path().join("config/wechat_policy.json").exists());
    }
    #[test]
    fn migrate_bindings_cli_dry_runs_by_default() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/projects.yaml"), &json!({"domains": {"personal": {"active_projects": [{"path": "/srv/fake"}]}}})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "migrate-bindings"]).unwrap();
        let Action::MigrateBindings { apply, .. } = args.command else { panic!("migrate-bindings") };
        let out = bindings_migration::run(&args.root, apply).unwrap();
        assert!(!apply && out.contains("personal 1") && !out.contains("/srv/fake"), "{out}");
        assert!(root.path().join("config/projects.yaml").is_file() && !root.path().join("config/repos.json").exists());
        assert!(Args::try_parse_from(["zeno-runtime", "migrate-bindings", "--dry-run", "--apply"]).is_err());
    }
    #[test]
    fn todo_ids_pin_cli_dry_runs_by_default() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "personal", "is_default": true}]})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "todo-ids-pin"]).unwrap();
        let Action::TodoIdsPin { apply, .. } = args.command else { panic!("todo-ids-pin") };
        assert!(!apply && todo_ids_migration::run(&args.root, apply).unwrap().contains("无需固定"));
        assert!(Args::try_parse_from(["zeno-runtime", "todo-ids-pin", "--dry-run", "--apply"]).is_err());
    }
    #[test]
    fn dispatch_migrate_cli_dry_runs_by_default() {
        let root = tempfile::tempdir().unwrap();
        util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "personal", "is_default": true}]})).unwrap();
        util::write_json(&root.path().join("state/auto_queue.json"), &json!({"entries": []})).unwrap();
        let args = Args::try_parse_from(["zeno-runtime", "--root", root.path().to_str().unwrap(), "dispatch-migrate"]).unwrap();
        let Action::DispatchMigrate { apply, .. } = args.command else { panic!("dispatch-migrate") };
        assert!(!apply && dispatch_migration::run(&args.root, apply).unwrap().contains("预演") && root.path().join("state/auto_queue.json").is_file());
        assert!(Args::try_parse_from(["zeno-runtime", "dispatch-migrate", "--dry-run", "--apply"]).is_err());
    }
    #[test]
    fn sessions_export_cli_takes_one_session_or_all() {
        let parse = |rest: &[&str]| Args::try_parse_from(["zeno-runtime", "sessions-export"].iter().chain(rest));
        let bad: [&[&str]; 3] = [&[], &["--legacy"], &["--legacy", "--id", "s_1", "--to", "x"]];
        for bad in bad { assert!(parse(bad).is_err(), "{bad:?}"); }
        let Action::SessionsExport { id, legacy, to } = parse(&["--legacy", "--to", "x"]).unwrap().command else { panic!("sessions-export") };
        assert!(id.is_none() && legacy && to == Some(PathBuf::from("x")));
        let Action::SessionsExport { id, legacy, to } = parse(&["--id", "s_1"]).unwrap().command else { panic!("sessions-export") };
        assert!(id.as_deref() == Some("s_1") && !legacy && to.is_none());
        let root = tempfile::tempdir().unwrap();
        assert!(sessions_export(root.path(), Some("s_none"), None).unwrap_err().contains("s_none"));
        assert!(!root.path().join("state").exists(), "looking writes nothing");
    }
    #[test]
    fn init_root_cli_parses_root_and_locale() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("data");
        let args = Args::try_parse_from(["zeno-runtime", "init-root", "--root", root.to_str().unwrap(), "--locale", "zh-CN"]).unwrap();
        let Action::InitRoot { locale } = args.command else { panic!("init-root") };
        init_root(&args.root, locale.as_deref()).unwrap();
        assert!(root.join("CLAUDE.md").is_file() && root.join("inbox/wechat/queue").is_dir() && !root.join("config/domains.json").exists());
        assert!(init_root(&root, Some("fr")).unwrap_err().contains("--locale"));
    }
    #[test]
    fn generated_plists_escape_paths_and_have_native_programs() {
        let (root, out) = (tempfile::Builder::new().prefix("zeno & data").tempdir().unwrap(), tempfile::tempdir().unwrap());
        util::write_json(&root.path().join("config/sources.json"), &json!({"version": 2, "connections": []})).unwrap();
        util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "personal", "is_default": true}]})).unwrap();
        generate(root.path(), Path::new("/code & checkout"), out.path()).unwrap();
        for entry in std::fs::read_dir(out.path()).unwrap() {
            let text = util::read_text(&entry.unwrap().path()).unwrap();
            roxmltree::Document::parse_with_options(&text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
            if text.contains(".watch</string>") { assert!(text.contains("<string>--mode</string><string>tick</string><string>--wechat-changed</string>") && text.contains("WatchPaths")); }
            if text.contains(".prescreen</string>") { assert!(text.contains("<string>tick</string></array><key>StartInterval</key><integer>60</integer>")); }
            assert!(!text.contains("python") && !text.contains(".py</string>") && text.contains("&amp;"));
        }
    }
}
