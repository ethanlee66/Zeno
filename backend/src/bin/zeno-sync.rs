use clap::Parser;
use std::path::PathBuf;
use zeno::channels::sync::{self, Options};

#[derive(Parser)]
#[command(about = "Incremental inbox synchronization")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::base::legacy::default_root())]
    root: PathBuf,
    #[arg(long, default_value = "all")] only: String,
    #[arg(long)] lock_wait: Option<f64>,
}
fn main() {
    if let Err(e) = zeno::base::runtime::install_signal_cleanup() {
        eprintln!("{e}");
        std::process::exit(1);
    }
    let a = Args::parse();
    let opts = Options { only: a.only, lock_wait: a.lock_wait };
    match sync::run(&a.root, &opts) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
            if v["busy"] == true { std::process::exit(sync::EXIT_BUSY); }
        }
        Err(e) => { eprintln!("zeno-sync: {e}"); std::process::exit(2); }
    }
}
