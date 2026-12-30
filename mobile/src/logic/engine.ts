/** Which model answers: what the computer offers, what is chosen, and how a choice is said to it. Reads the same catalog as the console. */

import { list, obj, str, type Json } from "./model.ts";

/** `runnerId`: the program that runs it. `provider`: the entry of the catalog, which one program can have several of. */
export interface Choice {
  runnerId: string;
  provider: string;
  /** Empty: whatever the program itself uses. */
  model: string;
  effortId: string;
  /** Empty: the model's own. */
  effort: string;
}
/** `null` follows the default. `undefined`: not touched, so nothing is said about it. */
export type Picked = Choice | null | undefined;

export interface Effort {
  id: string;
  values: string[];
  standard: string;
}
export interface Model {
  id: string;
  label: string;
  effort: Effort | null;
}
export interface Provider {
  key: string;
  runnerId: string;
  id: string;
  label: string;
  models: Model[];
}
export interface Offer {
  providers: Provider[];
  /** What answers or runs when nothing is chosen. */
  standard: Choice | null;
}
/** The same for both, unless a plugin such as T3 Code does the work: Zeno goes on answering itself. */
export interface Engines {
  chats: Offer;
  tasks: Offer;
}

const FAST = "fast";
const isExternal = (runnerId: string): boolean => runnerId.startsWith("external:");
/** Runners whose running turn can take a message mid-flight (`RUNNERS` in `backend/src/work/sessions/steer.rs`). */
const STEERABLE_RUNNERS = new Set(["claude", "codex", "fast"]);
export const runnerTakesSteer = (runnerId: string | undefined): boolean => STEERABLE_RUNNERS.has(runnerId ?? "");

function parseEffort(raw: unknown): Effort | null {
  const o = obj(raw);
  const values = list(o.values).map(str).filter(Boolean);
  return values.length ? { id: str(o.id) || "effort", values, standard: str(o.default) } : null;
}
const parseModel = (raw: unknown): Model | null => {
  const m = obj(raw);
  const id = str(m.id);
  return id ? { id, label: str(m.label) || id, effort: parseEffort(m.option) } : null;
};

/** Two entries with the same driver are the same program reached in two ways, e.g. Codex itself and through T3. */
const SAME: Record<string, string> = { antigravity: "agy", claudeagent: "claude" };
const ONCE = new Set(["agy", "claude", "codex", "opencode"]);

function parseProviders(raw: unknown): Provider[] {
  const seen = new Set<string>();
  const out: Provider[] = [];
  for (const entry of list(raw).map(obj)) {
    const id = str(entry.id);
    const runnerId = str(entry.runner_id);
    if (!id || !runnerId) continue;
    const driver = str(entry.driver).trim().toLowerCase();
    const same = SAME[driver] ?? driver;
    const key = `${runnerId}::${id}`;
    const once = ONCE.has(same) ? same : key;
    if (seen.has(once)) continue;
    seen.add(once);
    const models = list(entry.models).map(parseModel).filter((m) => m !== null);
    // The programs that come with Zeno also run without a named model. agy takes no effort then.
    if (!isExternal(runnerId) && runnerId !== FAST) {
      const effort = runnerId === "agy" ? null : (parseEffort(entry.default_option) ?? models.find((m) => m.effort)?.effort ?? null);
      models.push({ id: "", label: "", effort });
    }
    if (models.length) out.push({ key, runnerId, id, label: str(entry.label) || id, models });
  }
  return out;
}

export const providerOf = (engines: Offer, choice: Choice): Provider | null =>
  engines.providers.find((p) => p.runnerId === choice.runnerId && p.id === choice.provider) ??
  engines.providers.find((p) => p.runnerId === choice.runnerId && p.models.some((m) => m.id === choice.model)) ??
  null;
export const modelOf = (engines: Offer, choice: Choice): Model | null =>
  providerOf(engines, choice)?.models.find((m) => m.id === choice.model) ?? null;

const AGY_EFFORTS = ["low", "medium", "high", "xhigh", "max"];
/** agy runs an effort above the model's own at the highest one the model has. */
const lowered = (runnerId: string, effort: string, values: string[]): string =>
  runnerId === "agy" ? (AGY_EFFORTS.slice(0, AGY_EFFORTS.indexOf(effort) + 1).filter((e) => values.includes(e)).at(-1) ?? effort) : effort;

/** The effort a choice really runs with; empty when the model has none, or only the program knows it. */
export function effortOf(engines: Offer, choice: Choice): string {
  const effort = modelOf(engines, choice)?.effort;
  if (!effort) return "";
  return [lowered(choice.runnerId, choice.effort, effort.values), choice.model && effort.standard].find((v) => effort.values.includes(v)) ?? "";
}

/** A choice as the chat keeps it (`engine_pref`). */
export function parsePref(raw: unknown): Choice | null {
  const p = obj(raw);
  const engine = str(p.engine);
  const provider = str(p.provider);
  const model = str(p.model);
  if (engine === "fast_brain") return { runnerId: FAST, provider: FAST, model, effortId: "", effort: "" };
  if (engine !== "local_cli" || !provider) return null;
  return { runnerId: provider, provider: str(p.instance) || provider, model, effortId: "", effort: str(p.effort) };
}

function parseOffer(rawProviders: unknown, standard: unknown): Offer | null {
  const providers = parseProviders(rawProviders);
  return providers.length ? { providers, standard: parsePref(standard) } : null;
}
export function parseEngines(raw: unknown): Engines | null {
  const body = obj(raw);
  const chats = parseOffer(obj(body.catalog).all_providers, body.default);
  const tasks = obj(body.tasks);
  return chats && { chats, tasks: parseOffer(tasks.all_providers, tasks.default) ?? chats };
}

/** For a chat message. Said once, the chat keeps it. */
export function chatFields(pick: Picked): Json {
  if (pick === undefined) return {};
  if (pick === null) return { engine: "default" };
  const { runnerId, provider, model, effort } = pick;
  // The computer fills in who runs the fast one.
  if (runnerId === FAST) return { engine: "fast_brain", provider: "", model, effort: "" };
  return {
    engine: "local_cli",
    provider: runnerId,
    model,
    effort,
    ...(isExternal(runnerId) ? { instance: provider } : {}),
  };
}

/** For a message to a task, or one that starts it. `goesOn`: there is a session whose model this may change. */
export function taskFields(pick: Picked, goesOn: boolean): Json {
  if (pick === undefined) return {};
  if (pick === null) return goesOn ? { follow_default: true } : {};
  return { runner_id: pick.runnerId, ...sessionFields(pick) };
}
/** For a session that stays with its program. */
export const sessionFields = ({ provider, model, effortId, effort }: Choice): Json => ({
  provider,
  model,
  model_options: effortId && effort ? { [effortId]: effort } : {},
});

/** Another model; the effort stays if it was chosen and the new one knows it. */
export function choose(provider: Provider, model: Model, before: Choice | null): Choice {
  const values = model.effort?.values ?? [];
  const effort = lowered(provider.runnerId, before?.effort ?? "", values);
  return {
    runnerId: provider.runnerId,
    provider: provider.id,
    model: model.id,
    effortId: model.effort?.id ?? "",
    effort: values.includes(effort) ? effort : "",
  };
}
export const isSame = (a: Choice | null, b: Choice | null): boolean =>
  a === b || (a !== null && b !== null && a.runnerId === b.runnerId && a.provider === b.provider && a.model === b.model);
