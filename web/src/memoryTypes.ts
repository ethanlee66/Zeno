import type { EvolutionProposal } from "./types";

export type FactKind = "person" | "project" | "pref" | "rule" | "commit" | "fact" | "conflict";
export type FactOrigin = "owner" | "decision" | "inbound" | "legacy";
export type MemoryTarget = "memory" | "decisions" | "soul" | "domain_memory";
export type EntityKind = "person" | "project";

/** One memory line (`GET /api/memory/facts`). Ids are `mem:` ids without the prefix. */
export interface MemoryFact {
  id: string | null; target: MemoryTarget; text: string; kind: FactKind | null; by: FactOrigin | null;
  src: string[]; seen: string | null; until: string | null; section: string;
  archived: boolean; conflict: boolean; expired: boolean; editable: boolean;
  /** Entity page the line lives on (`people/<slug>`); for archived lines, the page it was archived from. */
  page?: string;
  /** Page an index line links to (`[[people/<slug>]] …`). */
  link?: string;
}
/** One entity page of a domain (`memory/domains/<id>/{people,projects}/<slug>.md`). */
export interface MemoryPage { key: string; entity: EntityKind; title: string; summary: string; facts: number; chars: number; linked: boolean; }
export interface MemoryFactsResponse {
  ok: boolean; scope: string; facts: MemoryFact[]; chars: number; max_chars: number;
  pages?: MemoryPage[]; page_max_chars?: number;
}

export type MemoryEditAction = "append" | "replace" | "archive" | "restore" | "split";
/** `split`: `ids` move to the entity page `title` (`kind` person | project, `text` = optional summary, `slug` optional). */
export interface MemoryEditRequest {
  scope: string; target?: MemoryTarget; action: MemoryEditAction; id?: string;
  text?: string; kind?: FactKind; until?: string; section?: string;
  ids?: string[]; title?: string; slug?: string;
}
export interface MemoryEditResponse { ok: boolean; id: string; warnings: string[]; error?: string; }

export interface EvidenceRef { src_id: string; excerpt: string; }
export type MemoryOp =
  | { op: "append"; kind: FactKind; text: string; until?: string; evidence: EvidenceRef[] }
  | { op: "replace"; id: string; base_text_hash: string; text: string; evidence: EvidenceRef[]; reason: string }
  | { op: "archive"; id: string; base_text_hash: string; reason: string }
  | { op: "conflict"; ids: string[]; text: string; evidence: EvidenceRef[] }
  | { op: "touch"; id: string; seen: string; add_src: string[] }
  | { op: "split_entity"; entity: EntityKind; title: string; slug?: string; ids: string[]; base_text_hashes: string[]; summary: string };
export interface ReviewOpPayload { op: MemoryOp; by?: FactOrigin; }
export type ProposalOpStatus = "pending" | "approved" | "rejected" | "stale";
export interface ProposalOp { id: string; status: ProposalOpStatus; summary: string; payload: ReviewOpPayload; note?: string; }

/** Evolution proposal as returned by the backend, including per-op memory payloads. */
export interface MemoryProposal extends Omit<EvolutionProposal, "status"> {
  status: EvolutionProposal["status"] | "partially_approved";
  ops?: ProposalOp[];
}

export type CheckupIssueType =
  | "expired" | "duplicate" | "missing_source" | "over_budget" | "unknown_domain" | "stale_conflict" | "stale" | "missing_id"
  | "broken_link" | "orphan_page" | "page_over_budget" | "duplicate_slug" | "legacy_pool";
export interface CheckupIssue { type: CheckupIssueType; id?: string; target: MemoryTarget | ""; detail: string; page?: string; }
export interface CheckupScopeReport {
  scope: string; label: string; facts: number; chars: number; max_chars: number; normalized_ids: number;
  counts: Partial<Record<CheckupIssueType, number>>; issues: CheckupIssue[];
}
export interface CheckupProposalRef { scope: string; proposal_id: string; ops: number; status: "created" | "merged" | "unchanged"; }
export interface CheckupReport { generated_at: string; today: string; scopes: CheckupScopeReport[]; proposals: CheckupProposalRef[]; errors?: string[]; }
export interface CheckupResponse { ok: boolean; report: CheckupReport | null; weekly_enabled?: boolean; }

/** Display order of checkup issue types (labels live in `t.memory.labels.checkupIssue`). */
export const CHECKUP_ISSUE_ORDER: CheckupIssueType[] = [
  "expired", "duplicate", "missing_source", "over_budget", "unknown_domain", "stale_conflict", "stale", "missing_id",
  "broken_link", "orphan_page", "page_over_budget", "duplicate_slug", "legacy_pool",
];
/** Selectable fact kinds, in display order. */
export const FACT_KINDS: FactKind[] = ["person", "project", "pref", "rule", "commit", "fact", "conflict"];
export const ENTITY_KINDS: EntityKind[] = ["person", "project"];

export type DreamMode = "off" | "shadow" | "propose";
export type DreamDropReason =
  | "invalid_op" | "no_evidence" | "foreign_src" | "fake_excerpt" | "origin_matrix" | "unknown_id" | "stale_id"
  | "domain_guard" | "duplicate" | "low_confidence" | "over_cap" | "rejected_before" | "invalid";
export interface DreamOpRef { op: MemoryOp["op"]; id?: string; source: "model" | "checkup"; }
export interface DreamDrop { op: string; reason: DreamDropReason; id?: string; }
/** One nightly consolidation audit row (`GET /api/memory/dreams`): counts, op types, ids and reason codes only. */
export interface DreamRun {
  at: string; domain: string; mode: DreamMode; trigger: "schedule" | "manual";
  status: "ok" | "skipped" | "failed"; reason?: string; since: string;
  evidence: number; new_evidence: number; history: number; dropped_evidence: number; corpus_chars: number;
  model_ops: number; claimed_origin_ignored: number;
  touch: DreamOpRef[]; touch_applied: number; content: DreamOpRef[]; checkup_archives: number; drops: DreamDrop[];
  proposal_id?: string; proposal_status?: "created" | "merged" | "unchanged";
  cursor_advanced: boolean; duration_ms: number; llm_ms: number;
  /** The habits pass of the same night; absent without typed session messages. */
  habits?: { learned: number; reworded: number; stopped: number };
}
export interface DreamRunsResponse {
  ok: boolean; runs: DreamRun[]; cursors: Record<string, { through: string; last_run_at: string }>; mode: DreamMode; time: string;
}

/** `active`, or why a learned habit stopped (`GET /api/memory/habits`). */
export type HabitState = "active" | "undone" | "contradicted" | "no_effect" | "displaced";
export interface LearnedHabit {
  id: string; text: string; state: HabitState; since: string; changed_at: string; rewrites: number; wide: boolean;
  /** The owner's own words behind the habit. */
  evidence: { src_id: string; excerpt: string }[];
}
export interface LearnedHabitsResponse { ok: boolean; max_active: number; domains: { domain: string; label: string; habits: LearnedHabit[] }[]; }

/** `config/memory.json` (effective values; defaults filled in). */
export interface MemoryConfig {
  budgets: Record<"pinned_chars" | "chat_domain_chars" | "triage_chars" | "patrol_per_domain_chars" | "mcp_chars" | "draft_chars" | "session_chars" | "domain_file_max_chars" | "entity_page_max_chars" | "fact_max_chars", number>;
  dreaming: {
    mode: DreamMode; time: string; max_ops_per_domain: number; min_confidence: number; auto_touch: boolean;
    first_run_lookback_days: number; lookback_days_max: number; corpus_max_chars: number; domains: string[];
  };
  checkup: { weekly: boolean; stale_days: number; conflict_stale_days: number };
  policy: { allow_ai_global_writes: boolean; global_write_sources: string[]; pattern_min_decisions: number };
}
/** Partial update: only the listed keys are written. */
export type MemoryConfigPatch = { [S in keyof MemoryConfig]?: Partial<MemoryConfig[S]> };
export interface MemoryConfigResponse { ok: boolean; config: MemoryConfig; file_exists?: boolean; error?: string; }

export const DREAM_MODES: DreamMode[] = ["off", "shadow", "propose"];

export type EvalVariant = "none" | "current" | "dreamed";
/** Offline replay metrics of one variant (`GET /api/memory/eval`): counts and rates only. */
export interface EvalMetrics {
  samples: number; failed: number; invalid_json: number; invalid_json_rate: number;
  adds: number; triage_adds: number; triage_adds_per_sample: number;
  rejected_total: number; reproposals: number; reproposal_rate: number;
  approved_total: number; approved_hit: number; recall: number;
  /** Approvals from owner decisions (explicit) vs todos created without a decision (implicit). */
  explicit_total: number; explicit_hit: number; recall_explicit: number;
  implicit_total: number; implicit_hit: number; recall_implicit: number;
  memory_chars_avg: number; prompt_chars_avg: number;
}
/** Variant minus `none`. */
export interface EvalDelta { reproposals: number; reproposal_rate: number; recall: number; recall_explicit: number; recall_implicit: number; triage_adds_per_sample: number; invalid_json_rate: number; memory_chars_avg: number; }
export interface EvalVariantReport {
  variant: EvalVariant; skipped?: string; overall: EvalMetrics; domains: Record<string, EvalMetrics>;
  delta_vs_none?: EvalDelta; domain_deltas?: Record<string, EvalDelta>;
}
export interface EvalReportSummary {
  file: string; version: number; generated_at: string; fixture: string; fixture_date: string; samples: number;
  domain?: string; model: string; dreamed_ops?: [number, number]; variants: EvalVariantReport[];
}
export interface EvalFixtureSummary {
  file: string; date: string; samples: number; domains: Record<string, number>;
  stats: { outcomes: number; matched: number; domain_mismatch: number; candidates: number };
}
export interface EvalProposalCounts { created: number; pending: number; approved: number; rejected: number; partially: number; }
export interface EvalWeekRow {
  week: string; proposals: Record<string, EvalProposalCounts>;
  dream: { runs: number; failed: number; proposed: number; touch_applied: number; dropped: Record<string, number> };
  decisions: { approved: number; rejected: number; later: number };
}
export interface EvalOnlineMetrics {
  weeks: EvalWeekRow[];
  reproposed: { rejected_decisions: number; reproposed_decisions: number; rejected_todos: number; reproposed_todos: number };
  injection: { domain: string; chars: number; budget: number }[];
}
export interface MemoryEvalResponse { ok: boolean; report: EvalReportSummary | null; fixture: EvalFixtureSummary | null; online: EvalOnlineMetrics; }
