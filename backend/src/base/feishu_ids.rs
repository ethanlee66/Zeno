//! Feishu ids and names that collected data is read with, and the caches the collector keeps for them.
use crate::base::util::{self, s, trim_or};
use serde_json::Value;
use std::{collections::{HashMap, HashSet}, path::Path};

pub(crate) const SELF_CACHE: &str = "state/feishu_self.json";
pub(crate) const P2P_PEER_CACHE: &str = "state/feishu_p2p_peers.json";

fn is_hex_prefixed(raw: &str, prefix: &str) -> bool {
    let t = raw.trim();
    t.starts_with(prefix) && t.len() >= prefix.len() + 7 && t[prefix.len()..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// True when `raw` is a bare Feishu chat id (`oc_<hex>`), which 1:1 (`p2p`) chats fall back to when unnamed.
pub fn is_raw_chat_id(raw: &str) -> bool {
    is_hex_prefixed(raw, "oc_")
}

pub fn is_human_peer_name(raw: &str) -> bool {
    let t = raw.trim();
    !(t.is_empty() || is_raw_chat_id(t) || is_hex_prefixed(t, "ou_"))
}

pub fn known_self_open_ids(root: &Path) -> HashSet<String> {
    util::read_json(&root.join(SELF_CACHE))
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, v)| s(&v["open_id"]).trim().to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

pub fn cached_p2p_peers(root: &Path) -> HashMap<String, String> {
    util::read_json(&root.join(P2P_PEER_CACHE))
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let name = s(v).trim().to_string();
            (!k.trim().is_empty() && is_human_peer_name(&name)).then(|| (k.trim().to_string(), name))
        })
        .collect()
}

/// Whether the `lark-cli` app of this profile is on Lark, the overseas edition of Feishu.
pub(crate) fn is_lark(profile: &str) -> bool {
    let doc = util::read_json(&util::home_dir().join(".lark-cli/config.json"));
    let apps = doc["apps"].as_array().map_or(&[][..], Vec::as_slice);
    let named = |app: &&Value| trim_or(&app["name"], "default") == if profile.trim().is_empty() { "default" } else { profile.trim() };
    apps.iter().find(named).or_else(|| apps.first().filter(|_| apps.len() == 1)).is_some_and(|app| s(&app["brand"]).eq_ignore_ascii_case("lark"))
}
