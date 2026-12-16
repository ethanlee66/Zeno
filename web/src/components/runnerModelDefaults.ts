import type { CodingLoopConfig, RunnerModelsResponse, TaskModelSel, TaskModelsConfig, TypeModelValue } from "../types";

/** Per-runner task-session default models (`coding_loop.models_by_runner`): which value a runner effectively has, which
 *  rows its catalog no longer lists, and the carry-over suggestion from another runner. Pure helpers, no React. */

export type ModelKey = keyof TaskModelsConfig;
export const MODEL_KEYS: ModelKey[] = ["default", "code", "general"];
export const EMPTY_MODELS: TaskModelsConfig = { default: null, code: null, general: null };

/** Same key order as the saved value, so re-picking the saved model is not a change. */
export const normSel = (v: TaskModelSel): TaskModelSel => ({ provider: v.provider, model: v.model, options: { ...(v.options ?? {}) } });
export const normModel = (v: TypeModelValue): TypeModelValue => (v === null || v === "runner_default" ? v : normSel(v));
export const toModels = (m: Partial<TaskModelsConfig> | null | undefined): TaskModelsConfig => ({
  default: m?.default ? normSel(m.default) : null, code: normModel(m?.code ?? null), general: normModel(m?.general ?? null),
});
export const sameModel = (a: TypeModelValue, b: TypeModelValue) => JSON.stringify(a) === JSON.stringify(b);
export const sameModels = (a: TaskModelsConfig, b: TaskModelsConfig) => MODEL_KEYS.every((k) => sameModel(a[k], b[k]));
const isEmpty = (m: TaskModelsConfig) => MODEL_KEYS.every((k) => m[k] === null);

/** Is the value usable on this runner? `null` / `"runner_default"` always are; a model needs its exact provider + model listed. */
export function modelAvailable(rm: RunnerModelsResponse, v: TypeModelValue): boolean {
  if (v === null || v === "runner_default") return true;
  return rm.providers.some((p) => p.id === v.provider && p.models.some((m) => m.id === v.model));
}

/** Rows holding a model the runner does not list (cards skip them when resolving). */
export const staleModelKeys = (rm: RunnerModelsResponse, m: TaskModelsConfig): ModelKey[] => MODEL_KEYS.filter((k) => !modelAvailable(rm, m[k]));

export type EffectiveSource = "entry" | "legacy" | "none";
const isSel = (v: TypeModelValue): v is TaskModelSel => v !== null && v !== "runner_default";
/** What runner `rm.runner_id` uses today, matching the backend (`models_for` + per-row stale skip): its own entry; else the
 *  legacy block when it sets anything and at least one of its models is listed here (or it names no model at all) —
 *  unlisted rows are flagged stale; else nothing (all rows empty), which is when a carry-over is suggested. */
export function effectiveRunnerModels(config: CodingLoopConfig, rm: RunnerModelsResponse): { models: TaskModelsConfig; source: EffectiveSource } {
  const entry = rm.runner_id ? config.models_by_runner?.[rm.runner_id] : undefined;
  if (entry) return { models: toModels(entry), source: "entry" };
  const legacy = toModels(config.models);
  const sels = MODEL_KEYS.map((k) => legacy[k]).filter(isSel);
  if (!isEmpty(legacy) && (sels.length === 0 || sels.some((v) => modelAvailable(rm, v)))) return { models: legacy, source: "legacy" };
  return { models: { ...EMPTY_MODELS }, source: "none" };
}

/** Rows to PATCH into `models_by_runner.<runner>`: an existing entry is merged per key, so only changed rows go (an
 *  untouched retired model would otherwise fail validation); a new entry is written whole — it becomes authoritative —
 *  with untouched unlisted rows sent as `null` (the backend skips them today anyway). `null` ⇒ nothing changed. */
export function modelsPatchRows(rm: RunnerModelsResponse, entryExists: boolean, saved: TaskModelsConfig, draft: TaskModelsConfig): Partial<TaskModelsConfig> | null {
  if (sameModels(saved, draft)) return null;
  const rows: Partial<Record<ModelKey, TypeModelValue>> = {};
  for (const k of MODEL_KEYS) {
    const changed = !sameModel(saved[k], draft[k]);
    if (changed) rows[k] = draft[k];
    else if (!entryExists) rows[k] = modelAvailable(rm, draft[k]) ? draft[k] : null;
  }
  return rows as Partial<TaskModelsConfig>;
}

/** Map one saved selection onto the runner by model id: a unique (provider, model) match keeps the option value the
 *  target model's single option descriptor accepts — renamed to the target's id, since runners name the same knob
 *  differently (T3 `thought_level`, agy `effort`, codex `reasoningEffort`); zero or several matches ⇒ `undefined`. */
export function carryModel(rm: RunnerModelsResponse, sel: TaskModelSel): TaskModelSel | undefined {
  const hits = rm.providers.flatMap((p) => p.models.filter((m) => m.id === sel.model).map((m) => ({ provider: p.id, entry: m })));
  if (hits.length !== 1) return undefined;
  const { provider, entry } = hits[0];
  const desc = entry.option;
  const src = Object.entries(sel.options ?? {});
  const value = desc && (sel.options?.[desc.id] ?? (src.length === 1 ? src[0][1] : undefined));
  const options: Record<string, string> = desc && value && desc.values.includes(value) ? { [desc.id]: value } : {};
  return { provider, model: sel.model, options };
}

export interface CarryOverSuggestion {
  models: TaskModelsConfig;
  /** Runner id the suggestion comes from; `null` ⇒ the legacy runner-independent settings. */
  from: string | null;
  /** Rows whose model has no unique counterpart on this runner (left empty), with the source model id. */
  unmatched: { key: ModelKey; model: string }[];
}

const stamp = (s: string | undefined) => {
  const n = s ? Date.parse(s) : NaN;
  return Number.isNaN(n) ? -Infinity : n;
};

/** Suggested defaults for a runner without its own (source `none`): the newest other runner entry that maps onto it, else
 *  the legacy block, mapped row by row with `carryModel`. `null` when there is nothing useful to carry over. */
export function deriveCarryOver(config: CodingLoopConfig, rm: RunnerModelsResponse): CarryOverSuggestion | null {
  if (!rm.runner_id || effectiveRunnerModels(config, rm).source !== "none") return null;
  const others = Object.entries(config.models_by_runner ?? {}).filter(([id]) => id !== rm.runner_id);
  others.sort(([, a], [, b]) => stamp(b.updated_at) - stamp(a.updated_at));
  // Newest other runner first, then the legacy block; the first source that carries anything over wins.
  const sources: [string | null, TaskModelsConfig][] = [...others.map(([id, e]): [string, TaskModelsConfig] => [id, toModels(e)]), [null, toModels(config.models)]];
  for (const [from, src] of sources) {
    const models: TaskModelsConfig = { ...EMPTY_MODELS };
    const unmatched: CarryOverSuggestion["unmatched"] = [];
    for (const k of MODEL_KEYS) {
      const v = src[k];
      if (!isSel(v)) { (models as Record<ModelKey, TypeModelValue>)[k] = v; continue; }
      const hit = carryModel(rm, v);
      if (hit) (models as Record<ModelKey, TypeModelValue>)[k] = hit;
      else unmatched.push({ key: k, model: v.model });
    }
    if (!isEmpty(models)) return { models, from, unmatched };
  }
  return null;
}
