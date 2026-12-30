//! What every native endpoint and tool call works with: the data root, the to-dos and who calls.
use crate::{base::{http::{Http, error_tr}, sources, util::Result}, data::todos::Todos};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Api {
    pub root: PathBuf,
    pub todos: Todos,
    pub mcp_binding: crate::data::mcp_binding::McpBinding,
    pub mcp_actor: crate::data::mcp_binding::McpActor,
}

impl Api {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            todos: Todos::new(&root), mcp_binding: Default::default(), mcp_actor: Default::default(), root,
        }
    }
    pub fn invalid_domain(&self) -> Result<Http> {
        Ok(error_tr(&self.root, 400, "invalid_domain", &[("choices", &sources::choices(&self.todos.registry()?))]))
    }
    pub fn list_todos(&self, domain: &str) -> Result<Vec<Value>> {
        let version = self.todos.version(domain)?;
        Ok(self.todos.list(domain, true)?.iter().map(|item| { let mut v = json!(item); v["version"] = json!(version); v }).collect())
    }
}
