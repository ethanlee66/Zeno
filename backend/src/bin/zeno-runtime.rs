use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use zeno::{brain::memory_eval, memory, root_init, runtime, sources, todos::Todos, util::{self, Result}};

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
    /// Does not create config/domains.json (the console's first-run welcome does that).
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
        ("watch", "watch", "watch"), ("feishu-events", "feishu-stream", "feishu"), ("wecom-events", "wecom-stream", "wecom"),
        ("catchup", "catchup", "catchup"), ("prescreen", "prescreen", "prescreen"), ("web", "", "web"),
    ] {
        let mut args = vec![bin.join(if mode.is_empty() { "zeno-server" } else { "zeno-event-router" }).to_string_lossy().into_owned()];
        if mode.is_empty() {
            args.extend(["--host".into(), "127.0.0.1".into(), "--port".into(), "3721".into(), "--web-dist".into(), code.join("web/dist").to_string_lossy().into_owned()]);
        } else {
            args.extend(["--mode".into(), mode.into()]);
        }
        let schedule = match suffix {
            "watch" => format!("<key>WatchPaths</key><array>{}</array><key>ThrottleInterval</key><integer>5</integer>", string(root.join(cfg["wechat"]["queue_dir"].as_str().unwrap_or("inbox/wechat/queue")).to_string_lossy())),
            "catchup" => format!("<key>StartCalendarInterval</key><array>{}</array>", [12, 18].into_iter().flat_map(|h| (1..=5).map(move |d| format!("<dict><key>Weekday</key><integer>{d}</integer><key>Hour</key><integer>{h}</integer><key>Minute</key><integer>30</integer></dict>"))).collect::<String>()),
            "prescreen" => "<key>StartInterval</key><integer>1800</integer>".into(),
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
        util::write_json(&root.path().join("config/sources.json"), &json!({"domains": {}})).unwrap();
        util::write_json(&root.path().join("config/domains.json"), &json!({"domains": [{"id": "personal", "is_default": true}]})).unwrap();
        generate(root.path(), Path::new("/code & checkout"), out.path()).unwrap();
        for entry in std::fs::read_dir(out.path()).unwrap() {
            let text = util::read_text(&entry.unwrap().path()).unwrap();
            roxmltree::Document::parse_with_options(&text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).unwrap();
            assert!(!text.contains("python") && !text.contains(".py</string>") && text.contains("&amp;"));
        }
    }
}
