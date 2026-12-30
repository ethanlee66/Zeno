//! T3 Code as a task runner: a `zeno-runner-v1` plugin around the T3 Code CLI (`t3`). See docs/coding-runners.md.
use clap::{Parser, Subcommand};
use serde_json::Value;
use std::{
    io::{self, Read},
    path::PathBuf,
    process::ExitCode,
};
use zeno::{base::{legacy, util}, engines::{runners::StartSessionRequest, t3_runner}};

#[derive(Parser)]
#[command(name = "zeno-runner-t3", about = "T3 Code runner plugin for Zeno")]
struct Cli {
    /// Zeno data root (defaults to ZENO_ROOT / standard discovery)
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print runner capabilities JSON (zeno-runner-v1)
    Manifest,
    /// Print available T3 Code providers and models JSON
    Models,
    /// Start a new T3 Code thread from StartSessionRequest JSON on stdin
    Start,
    /// Poll status & recent messages of an existing T3 Code thread
    Status {
        session_id: String,
        #[arg(long, default_value_t = 4)]
        messages: usize,
    },
    /// Send a follow-up message JSON ({ "message": "..." }) on stdin to an existing thread
    Send { session_id: String },
    /// Interrupt the active run of a thread; succeeds when nothing runs
    Stop { session_id: String },
    /// Open workspace in the T3 Code desktop app ({ "session_id", "workspace_path" } on stdin)
    Open,
}

fn read_stdin_json() -> util::Result<Value> {
    let mut buf = String::new();
    io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| format!("读取 stdin 失败：{e}"))?;
    serde_json::from_str(buf.trim()).map_err(|e| format!("stdin JSON 解析失败：{e}"))
}

fn run(cli: Cli) -> util::Result<Value> {
    let root = cli.root.unwrap_or_else(|| legacy::resolve_root().0);
    match cli.cmd {
        Cmd::Manifest => Ok(t3_runner::manifest(&root)),
        Cmd::Models => serde_json::to_value(t3_runner::list_models(&root)).map_err(|e| e.to_string()),
        Cmd::Start => {
            let v = read_stdin_json()?;
            let req: StartSessionRequest =
                serde_json::from_value(v).map_err(|e| format!("StartSessionRequest 格式错误：{e}"))?;
            t3_runner::start(&root, &req)
        }
        Cmd::Status { session_id, messages } => t3_runner::status(&root, &session_id, messages),
        Cmd::Send { session_id } => {
            let v = read_stdin_json()?;
            let msg = v["message"].as_str().unwrap_or("");
            t3_runner::send(&root, &session_id, msg)
        }
        Cmd::Stop { session_id } => t3_runner::stop(&root, &session_id),
        Cmd::Open => {
            let v = read_stdin_json()?;
            let ws = v["workspace_path"]
                .as_str()
                .or_else(|| v["repo_path"].as_str())
                .unwrap_or("")
                .trim();
            if ws.is_empty() {
                return Err("缺少 workspace_path".into());
            }
            t3_runner::open_in_app(&root, ws)
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(val) => {
            println!("{}", serde_json::to_string(&val).unwrap_or_else(|_| "{}".into()));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
