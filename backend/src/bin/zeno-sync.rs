use clap::Parser;
use std::path::PathBuf;
use zeno::sync::{self, Options, wechat::Backfill};

#[derive(Parser)]
#[command(about = "Incremental inbox synchronization")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())]
    root: PathBuf,
    #[arg(long, default_value = "all")] only: String,
    #[arg(long, default_value_t = 0)] backfill_hours: u32,
    #[arg(long, default_value = "")] backfill_chat: String,
    #[arg(long)] backfill_at_me_only: bool,
    #[arg(long)] lock_wait: Option<f64>,
}
fn main() {
    if let Err(e) = zeno::runtime::install_signal_cleanup() {
        eprintln!("{e}");
        std::process::exit(1);
    }
    let a = Args::parse();
    let opts = Options {
        only: a.only,
        backfill: Backfill { hours: a.backfill_hours as i64, chat: a.backfill_chat, at_me_only: a.backfill_at_me_only },
        lock_wait: a.lock_wait,
    };
    match sync::run(&a.root, &opts) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
            if v["busy"] == true { std::process::exit(sync::EXIT_BUSY); }
        }
        Err(e) => { eprintln!("zeno-sync: {e}"); std::process::exit(2); }
    }
}
