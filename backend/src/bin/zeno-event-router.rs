use clap::Parser;
use std::path::PathBuf;
use zeno::{base::{events, runtime}, work::draft_compose, server::router};

#[derive(Parser)]
#[command(about = "Local event guards, realtime streams, health and due reminders")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::base::legacy::default_root())]
    root: PathBuf,
    #[arg(long, value_parser = ["tick", "feishu-stream", "wecom-stream", "feishu-bot", "catchup", "prescreen", "health", "reminders", "housekeeping", "memory-dream", "runner-worker"])]
    mode: String,
    #[arg(long)] session: Option<String>,
    #[arg(long)] dry_run: bool,
    #[arg(long)] seed: bool,
    #[arg(long)] force: bool,
    #[arg(long)] skip_sync: bool,
    /// tick: every WeChat file in state/event_state.json `wechat_watch_files` and the queue directory is being watched.
    #[arg(long)] wechat_watched: bool,
    /// tick: one of the watched WeChat paths changed since the last tick.
    #[arg(long)] wechat_changed: bool,
}
fn main() {
    let a = Args::parse();
    let result = runtime::install_signal_cleanup().and_then(|_| {
        zeno::data::mcp_binding::clear_stale_run_binding(&a.root);
        router::run(&a.root, &router::Options {
            mode: a.mode, session: a.session, dry_run: a.dry_run, seed: a.seed, force: a.force, skip_sync: a.skip_sync,
            wechat_watched: a.wechat_watched, wechat_changed: a.wechat_changed,
        })
    });
    match result {
        Ok(doc) => {
            println!("{}", serde_json::to_string_pretty(&doc).unwrap());
            draft_compose::finish_background();
            if doc["ok"] == false { std::process::exit(1); }
        }
        Err(e) => {
            events::eprint("error", &format!("zeno-event-router: {}", events::redact(&e, 300)));
            draft_compose::finish_background();
            std::process::exit(2);
        }
    }
}
