//! Sending through the Feishu bot (`lark-cli` + interactive cards).
use super::BotTransport;
use crate::{base::{events::redact, runtime, util::{Result, s}}, channels::sync::feishu::profile_args};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct FeishuTransport { root: PathBuf, profile: String }

impl FeishuTransport {
    pub fn new(root: &Path, profile: impl Into<String>) -> Self { Self { root: root.to_path_buf(), profile: profile.into() } }

    fn run_lark(&self, args: &[&str], stdin: Option<&str>, timeout_secs: f64) -> Result<Value> {
        let mut cmd = vec!["lark-cli".to_string()];
        cmd.extend(profile_args(&self.profile));
        cmd.extend(args.iter().map(|a| (*a).into()));
        let out = runtime::run(&self.root, &cmd, timeout_secs, None, stdin);
        let stdout = out.stdout.trim();
        let parsed: Value = serde_json::from_str(stdout).unwrap_or_else(|_| json!({}));
        if out.code != 0 || parsed["ok"] == false {
            let err = [s(&parsed["error"]["message"]), s(&parsed["error"]), out.stderr.trim().into(), stdout.into()]
                .into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| format!("lark-cli exited with code {}", out.code));
            return Err(redact(&err, 240));
        }
        Ok(parsed)
    }

    fn send_interactive(&self, subcmd: &str, id_flag: &str, id_val: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        let card_str = serde_json::to_string(card).map_err(|e| e.to_string())?;
        let key = idem.map(str::trim).filter(|k| !k.is_empty()).map(|k| k.chars().take(48).collect::<String>());
        let mut args = vec!["im", subcmd, "--as", "bot", id_flag, id_val, "--msg-type", "interactive", "--content", "-"];
        if let Some(ref k) = key { args.extend(["--idempotency-key", k.as_str()]); }
        let id = pick(&self.run_lark(&args, Some(&card_str), 25.0)?, &["/data/message_id", "/message_id", "/data/id", "/id"]);
        Ok((!id.is_empty()).then_some(id))
    }

    fn post_json(&self, args: &[&str], body: &Value) -> Result<()> {
        self.run_lark(args, Some(&serde_json::to_string(body).map_err(|e| e.to_string())?), 20.0)?;
        Ok(())
    }
}

impl BotTransport for FeishuTransport {
    fn send_card(&self, owner_open_id: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        self.send_interactive("+messages-send", "--user-id", owner_open_id, card, idem)
    }
    fn reply_card(&self, message_id: &str, card: &Value, idem: Option<&str>) -> Result<Option<String>> {
        self.send_interactive("+messages-reply", "--message-id", message_id, card, idem)
    }
    fn patch_card(&self, message_id: &str, card: &Value) -> Result<()> {
        let card_str = serde_json::to_string(card).map_err(|e| e.to_string())?;
        self.post_json(&["im", "messages", "patch", "--as", "bot", "--message-id", message_id, "--data", "-"], &json!({"content": card_str}))
    }
    fn update_card_by_token(&self, token: &str, card: &Value) -> Result<()> {
        self.post_json(&["api", "POST", "/open-apis/interactive/v1/card/update", "--as", "bot", "--data", "-"], &json!({"token": token, "card": card}))
    }
}

pub(crate) fn pick(v: &Value, ptrs: &[&str]) -> String {
    ptrs.iter().filter_map(|p| v.pointer(p).map(s)).map(|t| t.trim().to_string()).find(|t| !t.is_empty()).unwrap_or_default()
}
