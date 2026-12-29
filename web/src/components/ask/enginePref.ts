// Ask Zeno's per-session engine choice: pure mapping between the wire pref, the shared picker's selection and the catalog.
import type { ChatEnginePref, ChatEngines, RunnerModelOptionDesc, RunnerModelsResponse, RunnerProviderOption } from "../../types";
import { readJsonStorage, writeJsonStorage } from "../../utils/common";
import { EMPTY_RUNNER_SELECTION, isEmptySelection, modellessOption, RUNNER_FAVORITES_KEY, type RunnerModelSelection } from "../RunnerModelPicker";
import { lowerAgyEffort } from "./engineDisplay";

const FAST_RUNNER_ID = "fast";
const AGY_EFFORT_SUFFIX = /-(low|medium|high|xhigh|max|none)$/i;
export const isExternal = (runnerId: string) => runnerId.startsWith("external:");
const text = (v: unknown) => (typeof v === "string" ? v.trim() : "");

/** Old agy ids carried the effort (`gemini-4-neon-medium`): model family + the explicit effort, else the suffix. */
export function splitAgyModel(model: string, effort: string): { model: string; effort: string } {
  const m = model.match(AGY_EFFORT_SUFFIX);
  return m ? { model: model.slice(0, m.index), effort: effort || m[1].toLowerCase() } : { model, effort };
}

const entriesOf = (catalog: RunnerModelsResponse | null, runnerId: string) =>
  (catalog?.all_providers ?? []).filter((p) => p.runner_id === runnerId);

/** Catalog entry of a pref: the named instance, else (prefs stored without one) the first entry listing the model. */
function entryOf(catalog: RunnerModelsResponse | null, runnerId: string, model: string, instance?: string): RunnerProviderOption | null {
  const entries = entriesOf(catalog, runnerId);
  if (instance) return entries.find((p) => p.id === instance) ?? null;
  return entries.find((p) => p.models.some((m) => m.id === model)) ?? entries[0] ?? null;
}

/** Effort option of a model; without a model the CLI default takes the runner's efforts, except agy (effort needs a model). */
function optionOf(entry: RunnerProviderOption | null, model: string): RunnerModelOptionDesc | null {
  if (!entry) return null;
  if (model) return entry.models.find((m) => m.id === model)?.option ?? null;
  return entry.runner_id === "agy" ? null : modellessOption(entry);
}

/** A stored pref checked against the catalog; null (follow the default) when its runner or model is gone. */
export function normalizeEnginePref(raw: unknown, engines: ChatEngines | null): ChatEnginePref | null {
  if (!engines || !raw || typeof raw !== "object") return null;
  const p = raw as Partial<ChatEnginePref>;
  const provider = text(p.provider), rawModel = text(p.model), catalog = engines.catalog;
  if (p.engine === "fast_brain") {
    const entry = entriesOf(catalog, FAST_RUNNER_ID)[0];
    const model = rawModel || entry?.models[0]?.id || "";
    return entry?.models.some((m) => m.id === model) ? { engine: "fast_brain", provider, model, effort: "" } : null;
  }
  if (p.engine !== "local_cli" || !provider) return null;
  const { model, effort } = provider === "agy" ? splitAgyModel(rawModel, text(p.effort)) : { model: rawModel, effort: text(p.effort) };
  if (!entriesOf(catalog, provider).length) {
    // The merged list drops a built-in whose driver the active runner also offers; it is still a usable engine.
    return catalog?.runners?.some((r) => r.id === provider && r.builtin && r.available)
      ? { engine: "local_cli", provider, model, effort } : null;
  }
  const entry = entryOf(catalog, provider, model, text(p.instance));
  if (!entry || (model && !entry.models.some((m) => m.id === model))) return null;
  const values = optionOf(entry, model)?.values ?? [];
  const runs = lowerAgyEffort(provider, effort, values);
  return {
    engine: "local_cli", provider, model,
    effort: values.includes(runs) ? runs : "",
    ...(isExternal(provider) && (model || text(p.instance)) ? { instance: entry.id } : {}),
  };
}

/** The session's pref as far as it can be judged now: `undefined` = session not loaded yet, raw while engines load. */
export const resolveEnginePref = (raw: ChatEnginePref | null | undefined, engines: ChatEngines | null): ChatEnginePref | null | undefined =>
  raw && engines ? normalizeEnginePref(raw, engines) : raw;

/** Send-body fields: null follows the default (clears the stored pref); unknown sends nothing, so the stored pref stays. */
export const enginePrefBody = (pref: ChatEnginePref | null | undefined): Partial<ChatEnginePref> | { engine: "default" } =>
  pref === undefined ? {} : pref ?? { engine: "default" };

export function prefToSelection(pref: ChatEnginePref | null, catalog: RunnerModelsResponse | null): RunnerModelSelection {
  if (!pref) return EMPTY_RUNNER_SELECTION;
  if (pref.engine === "fast_brain") return { runnerId: FAST_RUNNER_ID, provider: FAST_RUNNER_ID, model: pref.model, optionId: "", optionValue: "" };
  const entry = entryOf(catalog, pref.provider, pref.model, pref.instance);
  return {
    runnerId: pref.provider,
    provider: isExternal(pref.provider) ? pref.instance || (pref.model && entry?.id) || "" : pref.provider,
    model: pref.model,
    optionId: pref.effort ? optionOf(entry, pref.model)?.id ?? "effort" : "",
    optionValue: pref.effort,
  };
}

export function selectionToPref(sel: RunnerModelSelection, engines: ChatEngines | null): ChatEnginePref | null {
  if (isEmptySelection(sel)) return null;
  const runnerId = sel.runnerId || sel.provider;
  if (runnerId === FAST_RUNNER_ID) {
    // The catalog doesn't name the Fast Brain provider; the server accepts it empty and fills it in.
    const def = engines?.default;
    return { engine: "fast_brain", provider: def?.engine === "fast_brain" ? def.provider : "", model: sel.model, effort: "" };
  }
  return {
    engine: "local_cli", provider: runnerId, model: sel.model, effort: sel.optionValue,
    ...(isExternal(runnerId) && sel.provider ? { instance: sel.provider } : {}),
  };
}

/** Row key of the shared picker for a favourite saved by Ask Zeno's old one; null for external runners (no instance recorded). */
export function askFavoriteKey(key: string): string | null {
  const fast = key.match(/^fast_brain:[^:]*:(.+)$/);
  if (fast) return `${FAST_RUNNER_ID}::${FAST_RUNNER_ID}:${fast[1]}`;
  const cli = key.match(/^local_cli:(agy|claude|codex|opencode):(.*)$/);
  return cli ? `${cli[1]}::${cli[1]}:${cli[1] === "agy" ? splitAgyModel(cli[2], "").model : cli[2]}` : null;
}

/** One-time: move Ask Zeno's favourites to the shared list and drop the model picks that used to carry over between sessions. */
export function migrateModelStorage() {
  const saved = readJsonStorage<unknown>("zeno.ask.favoriteModels", null);
  if (Array.isArray(saved)) {
    const current = readJsonStorage<unknown>(RUNNER_FAVORITES_KEY, []);
    const moved = saved.map((k) => (typeof k === "string" ? askFavoriteKey(k) : null)).filter((k) => k !== null);
    writeJsonStorage(RUNNER_FAVORITES_KEY, [...new Set([...(Array.isArray(current) ? current : []), ...moved])]);
  }
  try {
    for (const key of ["zeno.ask.favoriteModels", "zeno.ask.enginePref", "zeno.runner.modelPref"]) window.localStorage.removeItem(key);
  } catch { /* storage unavailable */ }
}
