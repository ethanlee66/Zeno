//! On-demand read-only attachment refetch for a single normalized mail record (IMAP / EWS).
//!
//! Used when sync-time `_cache` has expired or a previously skipped attachment (e.g. before removing size caps)
//! needs to be fetched into a domain's attachment store or a TodoAgent session.
use super::{MailProvider, ProviderKind};
use crate::{
    base::{sources::{self, Collector}, util::{Result, s}},
    channels::sync::git,
    data::{attachment_store::Part, todos::Todos},
};
use serde_json::Value;
use std::path::Path;

/// Finds the configured mail account collector in `domain` matching `row["account"]`.
/// Non-empty `account` requires an exact match; single-collector fallback applies only to legacy rows without `account`.
pub fn find_collector(root: &Path, domain: &str, row: &Value) -> Option<Collector> {
    let reg = Todos::new(root).registry().ok()?;
    let (_, cols) = sources::load(root, &reg).ok()?;
    let acct = s(&row["account"]).trim().to_string();
    let mail_cols: Vec<Collector> = cols.into_iter().filter(|c| c.domain == domain && c.kind == "mail").collect();
    if !acct.is_empty() {
        return mail_cols.into_iter().find(|c| c.account.as_deref() == Some(acct.as_str()));
    }
    if mail_cols.len() == 1 {
        return mail_cols.into_iter().next();
    }
    None
}

/// Whether a mail collector is configured for `(domain, row["account"])`.
pub fn has_collector(root: &Path, domain: &str, row: &Value) -> bool {
    find_collector(root, domain, row).is_some()
}

/// Fetches the attachments of `row` using a caller-supplied provider (shared by live fetch and tests).
pub fn fetch_with(provider: &mut dyn MailProvider, row: &Value) -> Result<Vec<Part>> {
    let res = provider.fetch_message_attachments(row);
    provider.close();
    res
}

/// Connects to the configured IMAP/EWS server (strictly read-only) and fetches every attachment of `row`.
pub fn fetch_record_attachments(root: &Path, domain: &str, row: &Value) -> Result<Vec<Part>> {
    let col = find_collector(root, domain, row).ok_or_else(|| "未找到该邮件对应的邮箱账号配置".to_string())?;
    let kind = ProviderKind::parse(&s(&col.config["provider"]))?;
    let secret = git::token(root, &col.config).ok_or_else(|| "邮箱凭据缺失，无法联网补拉附件".to_string())?;
    let mut provider = kind.connect(&col.config, &secret)?;
    fetch_with(provider.as_mut(), row)
}
