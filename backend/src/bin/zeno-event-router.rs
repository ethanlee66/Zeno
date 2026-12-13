use clap::Parser;
use std::path::PathBuf;
use zeno::{events, runtime};

#[derive(Parser)]
#[command(about = "Local event guards, realtime streams, health and due reminders")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())]
    root: PathBuf,
    #[arg(long, value_parser = ["watch", "feishu-stream", "feishu-bot", "catchup", "prescreen", "health", "reminders", "morning-brief", "evening-wrapup", "weekly-review", "memory-dream", "verify-worker", "runner-worker"])]
    mode: String,
    #[arg(long)] session: Option<String>,
    #[arg(long)] dry_run: bool,
    #[arg(long)] seed: bool,
    #[arg(long)] force: bool,
    #[arg(long)] skip_sync: bool,
}
fn main() {
    let a = Args::parse();
    let result = runtime::install_signal_cleanup().and_then(|_| {
        zeno::mcp::binding::clear_stale_run_binding(&a.root);
        events::run(&a.root, &events::Options { mode: a.mode, session: a.session, dry_run: a.dry_run, seed: a.seed, force: a.force, skip_sync: a.skip_sync })
    });
    match result {
        Ok(doc) => {
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
            if doc["ok"] == false { std::process::exit(1); }
        }
        Err(e) => { eprintln!("zeno-event-router: {}", events::redact(&e, 300)); std::process::exit(2); }
    }
}
