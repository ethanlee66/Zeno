import { get, post } from "./api";
import type {
  CheckupResponse, DreamRunsResponse, LearnedHabitsResponse, MemoryConfigPatch, MemoryConfigResponse, MemoryEditRequest, MemoryEditResponse, MemoryEvalResponse, MemoryFactsResponse, MemoryProposal,
} from "./memoryTypes";

type OkErr = { ok: boolean; error?: string };
type ProposalRes = OkErr & { proposal: MemoryProposal };
type OpResult = { op_id: string; outcome: "approved" | "stale" | "rejected"; note: string };

/** `domain` is a domain id or `global`. */
export const fetchMemoryFacts = (domain: string, includeArchived: boolean) =>
  get<MemoryFactsResponse>("/api/memory/facts", { domain, include_archived: includeArchived ? 1 : undefined }, "memoryFacts");
export const editMemory = (req: MemoryEditRequest) => post<MemoryEditResponse>("/api/memory/edit", req, "editMemory");

export const fetchMemoryCheckup = () => get<CheckupResponse>("/api/memory/checkup", undefined, "memoryCheckup");
export const runMemoryCheckup = () => post<CheckupResponse>("/api/memory/checkup/run", {}, "memoryCheckup");

export const fetchMemoryProposals = () =>
  get<OkErr & { proposals: MemoryProposal[] }>("/api/evolution/proposals", undefined, "memoryProposals");
/** Approves the given ops (all pending ops when `opIds` is omitted) of the proposal version the owner reviewed. */
export const approveMemoryOps = (id: string, contentHash: string, opIds?: string[]) =>
  post<ProposalRes & { applied_path?: string; results?: OpResult[] }>("/api/evolution/approve", { id, confirm: true, content_hash: contentHash, op_ids: opIds }, "approveMemoryProposal");
export const rejectMemoryOps = (id: string, opIds?: string[]) =>
  post<ProposalRes>("/api/evolution/reject", { id, op_ids: opIds }, "rejectMemoryProposal");

export const fetchDreamRuns = (limit = 30) => get<DreamRunsResponse>("/api/memory/dreams", { limit }, "dreamRuns");
/** Starts a consolidation run in the background (`202`); results appear in the run log. */
export const runMemoryDream = (domain?: string, shadow?: boolean) =>
  post<{ ok: boolean; started: boolean; domains: string[]; mode: string }>("/api/memory/dream/run", { domain: domain || undefined, mode_override: shadow ? "shadow" : undefined }, "runDream");

export const fetchLearnedHabits = () => get<LearnedHabitsResponse>("/api/memory/habits", undefined, "learnedHabits");
/** Takes a habit back (it is never learned again) or puts an undone one in force again. */
export const editLearnedHabit = (domain: string, id: string, action: "undo" | "restore") =>
  post<OkErr>("/api/memory/habits", { domain, id, action }, "editLearnedHabit");

export const fetchMemoryConfig = () => get<MemoryConfigResponse>("/api/memory/config", undefined, "memoryConfig");
export const saveMemoryConfig = (config: MemoryConfigPatch) => post<MemoryConfigResponse>("/api/memory/config", { config }, "saveMemoryConfig");

/** Latest offline replay report summary, the frozen fixture's counts and weekly online metrics (no model call). */
export const fetchMemoryEval = () => get<MemoryEvalResponse>("/api/memory/eval", undefined, "memoryEval");
