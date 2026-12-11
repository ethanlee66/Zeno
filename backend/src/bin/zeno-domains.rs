use clap::Parser;
use std::path::PathBuf;
use zeno::domain_map;

#[derive(Parser)]
#[command(about = "Print the current domain map")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::legacy::default_root())]
    root: PathBuf,
    #[arg(long)] json: bool,
}
fn main() {
    let a = Args::parse();
    let result = if a.json {
        domain_map::build(&a.root).map(|v| serde_json::to_string_pretty(&v).unwrap())
    } else {
        domain_map::render(&a.root)
    };
    match result {
        Ok(text) => println!("{text}"),
        Err(e) => { eprintln!("zeno-domains: {e}"); std::process::exit(2); }
    }
}
