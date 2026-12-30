//! What a turn that Zeno runs itself needs from the parts above the runners. Whoever starts a turn passes it in
//! ([`super::managed_cli::run_worker`], [`super::resident::enable`]), so the runners know nothing about those parts.
use crate::{api_context::Api, records::runner::ManagedSessionMeta, util::Result};
use serde_json::Value;
use std::path::Path;

pub trait TurnHost: Sync {
    /// The tools `api`'s binding allows, as `tools/list` returns them.
    fn tools(&self, api: &Api) -> Result<Value>;
    fn call_tool(&self, api: &mut Api, name: &str, arguments: &Value) -> Result<Value>;
    /// The turn is over and stored.
    fn turn_ended(&self, root: &Path, meta: &ManagedSessionMeta);
}
