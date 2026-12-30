//! Runs the turns of managed sessions with everything they need: Zeno's own tools while they run (`crate::tools::mcp`), and what
//! follows when they end (`crate::work::sessions::settle`).
use crate::{
    base::util::Result,
    data::{api_context::Api, records::runner::ManagedSessionMeta},
    engines::runners::{host::TurnHost, managed_cli},
    work::sessions::settle,
    tools::mcp,
};
use serde_json::Value;
use std::path::Path;

pub struct ZenoHost;

impl TurnHost for ZenoHost {
    fn tools(&self, api: &Api) -> Result<Value> { mcp::schema::tools(api) }
    fn call_tool(&self, api: &mut Api, name: &str, arguments: &Value) -> Result<Value> { mcp::tools::call(api, name, arguments) }
    fn turn_ended(&self, root: &Path, meta: &ManagedSessionMeta) { settle::on_managed_turn_finished(root, meta); }
}

/// `zeno-event-router --mode runner-worker --session <id>` ([`managed_cli::run_worker`]).
pub fn run_worker(root: &Path, session_id: &str) -> Result<Value> { managed_cli::run_worker(root, session_id, &ZenoHost) }
