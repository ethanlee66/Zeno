use clap::{CommandFactory, FromArgMatches, Parser};
use std::{io::{self, BufRead, Read, Write}, path::PathBuf};
use zeno::{base::runtime, data::{api_context::Api, mcp_binding}, tools::mcp};

#[derive(Parser)]
#[command(about = "Native Zeno MCP server (newline-delimited JSON-RPC over stdio)")]
struct Args {
    #[arg(long, env = "ZENO_ROOT", default_value_os_t = zeno::base::legacy::default_root())]
    root: PathBuf,
    /// Bind this server to one background triage / Todo ADE run's domain (set by Zeno, never by the agent).
    #[arg(long, env = "ZENO_BIND_DOMAIN")] bind_domain: Option<String>,
    /// Permission mode of the bound run (e.g. triage_safe, todo_ade).
    #[arg(long, env = "ZENO_BIND_PERMISSION_MODE")] bind_permission_mode: Option<String>,
    /// Managed runner session id bound to this MCP process (`zeno_prepare_worktree`).
    #[arg(long, env = "ZENO_BIND_SESSION_ID")] bind_session_id: Option<String>,
    /// Optional task-session proposal id bound to this MCP process.
    #[arg(long, env = "ZENO_BIND_PROPOSAL_ID")] bind_proposal_id: Option<String>,
    /// Run binding file written by the brain dispatcher (read on every tool call).
    #[arg(long)] binding_file: Option<PathBuf>,
    /// Who drives this server (e.g. `chat` for Ask Zeno); todo writes by `chat` are audited.
    #[arg(long)] actor: Option<String>,
    /// Ask Zeno session id (audited chat actions; memory-proposal evidence). agy chat passes it via the environment
    /// its MCP server inherits.
    #[arg(long, env = "ZENO_CHAT_SESSION")] chat_session: Option<String>,
    /// Per-run nonce of a streaming chat run (set by Zeno in the per-run MCP config env).
    #[arg(long, env = "ZENO_CHAT_RUN_NONCE", hide_env_values = true)] chat_run_nonce: Option<String>,
    /// Loopback URL that answers this chat run's permission prompts.
    #[arg(long, env = "ZENO_CHAT_PERMISSION_URL")] chat_permission_url: Option<String>,
    /// Dispatch nonce of an interactive chat turn (set by Zeno in the per-run MCP config env / agy's env).
    #[arg(long, env = "ZENO_CHAT_DISPATCH_NONCE", hide_env_values = true)] chat_dispatch_nonce: Option<String>,
    /// Loopback URL that takes this chat turn's `zeno_dispatch` calls.
    #[arg(long, env = "ZENO_CHAT_DISPATCH_URL")] chat_dispatch_url: Option<String>,
    /// Background triage run event id (set by the dispatcher for triage sources only).
    #[arg(long)] triage_event: Option<String>,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let matches = Args::command().get_matches();
    let args = Args::from_arg_matches(&matches)?;
    runtime::install_signal_cleanup().map_err(io::Error::other)?;
    let root = zeno::base::util::canonicalize(&args.root)?;
    // stderr only: stdout is the JSON-RPC channel.
    eprintln!("zeno-mcp: data root {} (source: {})", root.display(), zeno::base::legacy::root_source(&matches, "root"));
    let mut api = Api::new(root);
    api.mcp_binding = mcp_binding::McpBinding {
        domain: args.bind_domain, permission_mode: args.bind_permission_mode, binding_file: args.binding_file,
        env_token: std::env::var(mcp_binding::ENV_RUN_TOKEN).ok(),
        session_id: args.bind_session_id,
        proposal_id: args.bind_proposal_id,
    };
    api.mcp_actor = mcp_binding::McpActor {
        actor: args.actor.unwrap_or_default(), session: args.chat_session.unwrap_or_default(),
        run_nonce: args.chat_run_nonce.unwrap_or_default(),
        permission_url: args.chat_permission_url.unwrap_or_default(), triage_event: args.triage_event.unwrap_or_default(),
        chat_env: std::env::var(mcp_binding::ENV_MCP_ACTOR).is_ok_and(|v| v.trim() == "chat"),
        dispatch_nonce: args.chat_dispatch_nonce.unwrap_or_default(), dispatch_url: args.chat_dispatch_url.unwrap_or_default(),
        unbound: std::env::var(mcp_binding::ENV_UNBOUND).is_ok_and(|v| v.trim() == "1"),
    };
    let (stdin, mut out) = (io::stdin(), io::stdout().lock());
    let mut input = stdin.lock();
    loop {
        let mut line = String::new();
        let n = Read::by_ref(&mut input).take(4_000_001).read_line(&mut line)?;
        if n == 0 { break; }
        if n > 4_000_000 { return Err(io::Error::other("MCP line exceeds 4 MB").into()); }
        if line.trim().is_empty() { continue; }
        let response = match serde_json::from_str(&line) {
            Ok(msg) => mcp::handle(&mut api, &msg),
            Err(_) => Some(mcp::error(serde_json::Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            writeln!(out, "{response}")?;
            out.flush()?;
        }
    }
    Ok(())
}
