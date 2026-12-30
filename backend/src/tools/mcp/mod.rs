//! MCP JSON-RPC over stdio and HTTP, sharing domain-safe native services.
mod attachments;
pub mod schema;
pub mod tools;
use crate::{
    base::{events::object, i18n::Locale, prompts, util::s},
    data::{api_context::Api, domain_map, mcp_binding::TOOL_NAMES},
    knowledge::memory,
};
use serde_json::{Value, json};

pub const PROTOCOLS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

struct RpcError { code: i64, message: String }
impl From<String> for RpcError {
    fn from(message: String) -> Self { Self { code: -32603, message } }
}

fn resource(api: &Api, uri: &str) -> std::result::Result<String, RpcError> {
    let loc = crate::base::runtime::locale(&api.root);
    Ok(match uri {
        "zeno://rules/triage" => format!("{}\n---\n\n{}", domain_map::render(&api.root)?, prompts::get("triage_rules", loc)),
        "zeno://rules/soul" => memory::soul_text(&api.root)?,
        // Global-only views: lines/rows that belong to a domain never leave through these resources.
        "zeno://rules/memory" => memory::global_memory_text(&api.root)?,
        "zeno://rules/decisions" => memory::global_decisions_text(&api.root)?,
        "zeno://rules/projects" => serde_json::to_string_pretty(&crate::data::projects::read_repos(&api.root)?.unwrap_or_else(|| json!({"version": 1, "repos": []}))).map_err(|e| e.to_string())?,
        _ => return Err(RpcError { code: -32002, message: match crate::base::legacy::removed(uri) {
            Some(why) => format!("Resource removed: {uri} ({why})"),
            None => format!("Unknown resource URI: {uri}"),
        } }),
    })
}

fn init_instructions(loc: Locale, domains: &str, chat_run: bool) -> String {
    let mut instructions = prompts::tr(loc, "mcp.instructions", &[("domains", domains)]);
    // The patrol workflow names tools a chat run does not get.
    if !chat_run { instructions.push_str(prompts::text(loc, "mcp.instructions.patrol")); }
    instructions
}

fn daily_triage_text(loc: Locale, map: &str, domains: &str) -> String {
    prompts::tr(loc, "mcp.daily", &[("map", map), ("domains", domains), ("rules", prompts::get("triage_rules", loc))])
}

pub fn handle(api: &mut Api, msg: &Value) -> Option<Value> {
    if let Some(batch) = msg.as_array() {
        let replies: Vec<_> = batch.iter().filter(|m| m.is_object()).filter_map(|m| handle(api, m)).collect();
        return (!replies.is_empty()).then(|| json!(replies));
    }
    if !msg.is_object() { return Some(error(Value::Null, -32600, "Invalid Request")); }
    let (method, id, mut params) = (s(&msg["method"]), msg["id"].clone(), object(&msg["params"]));
    // Pre-rename tool names, prompt names and resource URIs (crate::base::legacy) are served under the new names.
    if method == "tools/call" || method == "prompts/get" {
        let canonical = crate::base::legacy::tool_name(&s(&params["name"])).into_owned();
        params["name"] = json!(canonical);
    }
    if method == "resources/read" {
        let canonical = crate::base::legacy::resource_uri(&s(&params["uri"])).into_owned();
        params["uri"] = json!(canonical);
    }
    if id.is_null() && method.starts_with("notifications/") { return None; }
    if method == "tools/call" && !TOOL_NAMES.contains(&s(&params["name"]).as_str()) {
        let name = s(&params["name"]);
        let msg = match crate::base::legacy::removed(&name) { Some(why) => format!("Tool removed: {name} ({why})"), None => format!("Unknown tool: {name}") };
        return Some(error(id, -32601, msg));
    }
    if matches!(method.as_str(), "tools/call" | "resources/read") && let Err(e) = api.mcp_binding.check() {
        return Some(error(id, -32001, e));
    }
    if method == "prompts/get" && params["name"] != "zeno_daily_triage" {
        return Some(error(id, -32602, format!("Unknown prompt: {}", s(&params["name"]))));
    }
    let result = (|| -> std::result::Result<Value, RpcError> {
        match method.as_str() {
            "initialize" => {
                let req = params["protocolVersion"].as_str().unwrap_or("2024-11-05");
                let version = if PROTOCOLS.contains(&req) { req } else { PROTOCOLS[0] };
                let loc = crate::base::runtime::locale(&api.root);
                let domains = api.todos.registry()?.domains.iter().map(|d| format!("{} = {}", d.id, d.label)).collect::<Vec<_>>().join(prompts::text(loc, "mcp.domain_sep"));
                let instructions = init_instructions(loc, &domains, tools::is_chat_run(api));
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}, "resources": {"subscribe": false, "listChanged": false}, "prompts": {"listChanged": false}},
                    "serverInfo": {"name": "zeno-local", "version": "1.0.0"},
                    "instructions": instructions,
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": schema::tools(api)?})),
            "tools/call" if api.mcp_actor.unbound => {
                let why = prompts::text(crate::base::runtime::locale(&api.root), "mcp.unbound");
                Ok(json!({"content": [{"type": "text", "text": why}], "isError": true}))
            }
            "tools/call" => {
                let name = s(&params["name"]);
                Ok(match tools::call(api, &name, &object(&params["arguments"])) {
                    Ok(res) => json!({"content": [{"type": "text", "text": serde_json::to_string(&res).unwrap()}], "isError": res["ok"] == false}),
                    Err(e) => json!({"content": [{"type": "text", "text": format!("Tool error ({name}): {e}")}], "isError": true}),
                })
            }
            "resources/list" => Ok(json!({"resources": schema::resources()})),
            "resources/read" => {
                let uri = s(&params["uri"]);
                Ok(json!({"contents": [{"uri": uri, "mimeType": if uri == "zeno://rules/projects" { "application/json" } else { "text/markdown" }, "text": resource(api, &uri)?}]}))
            }
            "prompts/list" => Ok(json!({"prompts": schema::prompts()})),
            "prompts/get" => {
                let loc = crate::base::runtime::locale(&api.root);
                let domains = api.todos.registry()?.domains.iter().map(|d| format!("zeno_get_inbox(domain='{}', only_unconverted=True)", d.id)).collect::<Vec<_>>().join(prompts::text(loc, "mcp.list_sep"));
                let text = daily_triage_text(loc, &domain_map::render(&api.root)?, &domains);
                Ok(json!({"description": prompts::text(loc, "mcp.daily.description"), "messages": [{"role": "user", "content": {"type": "text", "text": text}}]}))
            }
            _ => Err(RpcError { code: -32601, message: format!("Method not found: {method}") }),
        }
    })();
    match result {
        Ok(value) => Some(json!({"jsonrpc": "2.0", "id": id, "result": value})),
        Err(_) if id.is_null() => None,
        Err(e) => Some(error(id, e.code, e.message)),
    }
}

#[cfg(test)]
mod tests;
