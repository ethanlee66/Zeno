//! Evolution proposals as stored in `state/evolution/<id>.json` (`crate::learning::evolution` makes and applies them).
use crate::base::util;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const KIND_MEMORY_UPDATE: &str = "memory_update";
pub const KIND_SKILL_EVOLUTION: &str = "skill_evolution";
pub const KIND_NOTE_EDIT: &str = "note_edit";
pub const STATUS_PENDING: &str = "pending_approval";
pub const STATUS_APPROVED: &str = "approved";
pub const STATUS_REJECTED: &str = "rejected";
pub const STATUS_PARTIAL: &str = "partially_approved";
pub const OP_PENDING: &str = "pending";
pub const OP_APPROVED: &str = "approved";
pub const OP_REJECTED: &str = "rejected";
pub const OP_STALE: &str = "stale";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvolutionProposal {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub title: String,
    pub reason: String,
    pub target: String,
    pub section_or_skill: String,
    #[serde(default = "util::default_true")] pub local_only: bool,
    /// Skill body, legacy memory line, or (when `ops` is set) the op summaries one per line.
    pub content: String,
    #[serde(default)] pub evidence_ids: Vec<String>,
    /// `pending_approval` while any op is pending; then `approved` / `rejected` / `partially_approved`.
    pub status: String,
    pub content_hash: String,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub applied_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub applied_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub ops: Vec<ProposalOp>,
}

/// One independently approvable change. `id` is a hash of `payload`; `status` is pending / approved / rejected / stale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProposalOp {
    pub id: String,
    pub status: String,
    #[serde(default)] pub summary: String,
    pub payload: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub note: String,
}

impl ProposalOp {
    pub fn new(payload: Value, summary: String) -> Self { Self { id: op_id(&payload), status: OP_PENDING.into(), summary, payload, note: String::new() } }
}

pub fn op_id(payload: &Value) -> String { util::sha256(payload.to_string(), 12) }
