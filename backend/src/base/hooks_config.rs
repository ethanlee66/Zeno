//! The settings of the inbound webhooks (`config/hooks.json`): the hooks and the port of their own listener.
use crate::base::util::{self};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) const BODY_DEDUP_TTL_SECS: u64 = 10 * 60;
fn default_auth_type() -> String { "hmac_sha256".into() }
fn default_action() -> String { "notify_main".into() }
fn default_min_interval() -> u64 { 15 }
fn default_body_dedup() -> u64 { BODY_DEDUP_TTL_SECS }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookRule {
    pub id: String,
    #[serde(default)] pub enabled: bool,
    pub domain: String,
    #[serde(default)] pub label: String,
    #[serde(default = "default_auth_type")] pub auth_type: String,
    #[serde(default)] pub secret_keychain: String,
    #[serde(default)] pub secret_env: String,
    #[serde(default = "default_action")] pub action: String,
    #[serde(default)] pub skill_id: String,
    #[serde(default = "default_min_interval")] pub min_interval_seconds: u64,
    #[serde(default = "default_body_dedup")] pub body_dedup_seconds: u64,
    #[serde(default)] pub match_field: String,
    #[serde(default)] pub match_equals: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HookListener { #[serde(default)] pub port: u16 }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HooksConfig {
    #[serde(default)] pub allowed_hosts: Vec<String>,
    #[serde(default)] pub listener: HookListener,
    #[serde(default)] pub hooks: Vec<HookRule>,
}

pub fn load_config(root: &Path) -> HooksConfig {
    util::read_typed::<HooksConfig>(&root.join("config/hooks.json")).ok().flatten().unwrap_or_default()
}

pub fn listener_port(root: &Path) -> Option<u16> { Some(load_config(root).listener.port).filter(|p| *p != 0) }
