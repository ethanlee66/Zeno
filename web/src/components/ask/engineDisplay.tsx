import { useId, type ReactNode } from "react";
import { Cpu, Zap } from "lucide-react";
import { tr } from "../../i18n";
import type { BrainProviderInfo, ChatEnginePref, ChatEngines, ChatPermissionMode } from "../../types";

export const normalizeChatPermissionMode = (mode?: string | null): ChatPermissionMode =>
  mode === "full_access" ? "full_access" : mode === "review" ? "review" : "sandbox";

/** True when the active Ask Zeno engine supports live in-flight message steering without killing the turn (`claude`, `fast_brain`). */
export function engineSupportsLiveSteer(
  pref: ChatEnginePref | null | undefined,
  engines: ChatEngines | null | undefined,
): boolean {
  const effective = pref ?? engines?.default ?? null;
  if (!effective) return false;
  return effective.engine === "fast_brain" || (effective.engine === "local_cli" && effective.provider === "claude");
}

/** `zh` is the localized one-word description (field name kept for existing callers); `level` runs from 0 (none) over 1 (low) to 5 (max) and 6 (beyond). */
export interface EffortDisplay { id: string; label: string; shortLabel?: string; zh: string; level: number; }
export interface AccessBoundaryInfo { shortLabel: string; detail: string; tone: "sandbox" | "approval" | "readonly" | "fast" | "full_access"; }
interface ModelLabelEntry { display: string; short: string; }

const EFFORT_ROWS: Array<[string, string, string, number]> = [
  ["none", "None", "None", 0],
  ["off", "Off", "Off", 0],
  ["minimal", "Minimal", "Min", 0.5],
  ["low", "Low", "Low", 1],
  ["medium", "Medium", "Med", 2],
  ["high", "High", "High", 3],
  ["xhigh", "Extra", "Extra", 4],
  ["extra-high", "Extra", "Extra", 4],
  ["max", "Max", "Max", 5],
  ["ultra", "Ultra", "Ultra", 6],
  ["ultracode", "Ultracode", "UCode", 6],
  ["ultrathink", "Ultrathink", "UThink", 6],
];

const EFFORT_DISPLAY: Record<string, Omit<EffortDisplay, "zh">> = Object.fromEntries(
  EFFORT_ROWS.map(([id, label, shortLabel, level]) => [id, { id, label, shortLabel, level }]),
);

export const getEffortDisplay = (effort: string): EffortDisplay => {
  const key = effort.trim().toLowerCase(), t = tr().ask.engine;
  const row = EFFORT_DISPLAY[key];
  if (row) return { ...row, zh: t.effortDesc[key] ?? key };
  return { id: key, label: key ? key[0].toUpperCase() + key.slice(1) : t.default, zh: effort || t.default, level: 3 };
};

const AGY_EFFORTS = ["low", "medium", "high", "xhigh", "max"];
const AGY_EFFORT_SUFFIX = /-(low|medium|high|xhigh|max|none)$/i;

/** Old agy ids carried the effort (`gemini-4-neon-medium`): model family + the explicit effort, else the suffix (`none` → `""`). */
export function splitAgyModel(model: string, effort: string): { model: string; effort: string } {
  const m = model.match(AGY_EFFORT_SUFFIX);
  if (!m) return { model, effort };
  const suf = m[1].toLowerCase();
  return { model: model.slice(0, m.index), effort: effort || (suf === "none" ? "" : suf) };
}

/** agy runs an effort above the model's own (saved for another model, or by an older version) at the highest one it has. */
export const lowerAgyEffort = (runnerId: string | undefined, effort: string, values: string[]): string =>
  runnerId === "agy" ? AGY_EFFORTS.slice(0, AGY_EFFORTS.indexOf(effort) + 1).filter((e) => values.includes(e)).at(-1) ?? effort : effort;

/** How far an effort opens the aperture: 0 at low, 1 at max, closed (below 0) without reasoning. */
export const effortDepth = (effort: string) => (effort ? Math.min(1.12, (getEffortDisplay(effort).level - 1) / 4) : -0.25);

const KNOWN_MODEL_ROWS: Array<[string, string, string]> = [
  ["gemini-4-neon-medium", "Gemini 4 Neon", "4 Neon"], ["gemini-4-neon", "Gemini 4 Neon", "4 Neon"],
  ["gemini-4-carbon-medium", "Gemini 4 Carbon", "4 Carbon"], ["gemini-4-carbon", "Gemini 4 Carbon", "4 Carbon"],
  ["gemini-4-hydrogen-medium", "Gemini 4 Hydrogen", "4 Hydrogen"], ["gemini-4-hydrogen", "Gemini 4 Hydrogen", "4 Hydrogen"],
  ["gemini-pro-orchestrator-neon", "Orchestrator (Neon)", "Orchestrator (Neon)"],
  ["gemini-pro-orchestrator-carbon", "Orchestrator (Carbon)", "Orchestrator (Carbon)"],
  ["gemini-pro-orchestrator-argon", "Orchestrator (Argon)", "Orchestrator (Argon)"],
  ["gemini-pro-orchestrator", "Orchestrator", "Orchestrator"],
  ["claude-opus-5-5-medium", "Claude Opus 5.5", "Opus 5.5"], ["claude-opus-5-5", "Claude Opus 5.5", "Opus 5.5"],
  ["claude-sonnet-5-5-medium", "Claude Sonnet 5.5", "Sonnet 5.5"], ["claude-sonnet-5-5", "Claude Sonnet 5.5", "Sonnet 5.5"],
  ["sonnet", "Claude Sonnet", "Sonnet"], ["opus", "Claude Opus", "Opus"], ["haiku", "Claude Haiku", "Haiku"],
  ["gpt-5.4", "GPT-5.4", "GPT-5.4"], ["gpt-5.3-codex", "GPT-5.3 Codex", "5.3 Codex"],
  ["gpt-4o-mini", "GPT-4o mini", "4o mini"], ["o3", "o3", "o3"],
];
const KNOWN_MODELS: Record<string, ModelLabelEntry> = Object.fromEntries(KNOWN_MODEL_ROWS.map(([k, display, short]) => [k, { display, short }]));
const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

function formatDynamicSlug(raw: string): ModelLabelEntry {
  const cleaned = raw.replace(AGY_EFFORT_SUFFIX, "");
  const orch = cleaned.match(/^gemini-pro-orchestrator-(.+)$/i);
  if (orch) { const l = `Orchestrator (${cap(orch[1])})`; return { display: l, short: l }; }
  const claude = cleaned.match(/^claude-(opus|sonnet|haiku|fable)-(\d+)(?:-(\d{1,2}))?(?:-.+)?$/i);
  if (claude) { const f = cap(claude[1].toLowerCase()), v = claude[3] ? `${claude[2]}.${claude[3]}` : claude[2]; return { display: `Claude ${f} ${v}`, short: `${f} ${v}` }; }
  const gem = cleaned.match(/^gemini-(\d+(?:\.\d+)?)-(.+)$/i);
  if (gem) { const rest = gem[2].split("-").map(cap).join(" "); return { display: `Gemini ${gem[1]} ${rest}`, short: `${gem[1]} ${rest}` }; }
  const named = cleaned.match(/^gemini-([a-z].*)$/i);
  if (named) { const rest = named[1].split("-").map(cap).join(" "); return { display: `Gemini ${rest}`, short: rest }; }
  return { display: raw, short: raw };
}

export function formatModelDisplay(model: string, providerLabel?: string): ModelLabelEntry {
  const t = model.trim(), te = tr().ask.engine;
  return !t ? { display: te.cliDefaultModel, short: providerLabel ? te.providerDefault(providerLabel) : te.default } : KNOWN_MODELS[t.toLowerCase()] ?? formatDynamicSlug(t);
}

export function brainModelLabel(provider: BrainProviderInfo | undefined, model: string, cliDefaultLabel: string): string {
  const trimmed = model.trim();
  if (!trimmed) return cliDefaultLabel;
  const fromCli = provider?.model_labels?.[trimmed]?.trim();
  if (fromCli && fromCli !== trimmed) return fromCli;
  return formatModelDisplay(trimmed, provider?.label).display;
}

export function brainModelEfforts(provider: BrainProviderInfo | undefined, model: string): string[] {
  if (!provider) return [];
  const trimmed = model.trim();
  if (trimmed && provider.model_efforts && Object.prototype.hasOwnProperty.call(provider.model_efforts, trimmed)) {
    return provider.model_efforts[trimmed].filter(Boolean);
  }
  return provider.efforts.filter(Boolean);
}

export interface ResolvedBrainModel {
  model: string;
  isPreset: boolean;
  validEfforts: string[];
  effort: string;
}

export function resolveBrainModel(
  provider: BrainProviderInfo | undefined,
  rawModel: string,
  rawEffort: string,
): ResolvedBrainModel {
  const trimmedModel = rawModel.trim();
  const trimmedEffort = rawEffort.trim().toLowerCase();
  if (!provider) {
    return { model: trimmedModel, isPreset: trimmedModel === "", validEfforts: [], effort: trimmedEffort };
  }
  let resolvedModel = trimmedModel;
  let impliedEffort = trimmedEffort;
  if (trimmedModel && !provider.models.includes(trimmedModel) && provider.id === "agy") {
    const split = splitAgyModel(trimmedModel, trimmedEffort);
    if (provider.models.includes(split.model)) {
      resolvedModel = split.model;
      impliedEffort = split.effort;
    }
  }
  const isPreset = provider.models.includes(resolvedModel);
  const validEfforts = brainModelEfforts(provider, resolvedModel);
  const lowered = lowerAgyEffort(provider.id, impliedEffort, validEfforts);
  const effort = lowered && validEfforts.includes(lowered) ? lowered : "";
  return { model: resolvedModel, isPreset, validEfforts, effort };
}

export const formatChatPermissionMode = (mode?: ChatPermissionMode): string => {
  const t = tr().ask.engine;
  if (mode === "full_access") return t.permFull;
  if (mode === "review") return t.permReview;
  return t.permSandbox;
};

export function getAccessBoundary(opt: { engine: string; provider: string; label: string } | null, mode: ChatPermissionMode = "sandbox"): AccessBoundaryInfo {
  const t = tr().ask.engine;
  if (!opt) return { shortLabel: t.restricted, detail: t.restrictedDetail, tone: "readonly" };
  if (opt.engine === "fast_brain") return { shortLabel: t.fastShort, detail: t.fastDetail, tone: "fast" };
  if (mode === "full_access") {
    const detail = opt.provider === "claude" ? t.fullClaude : opt.provider === "agy" ? t.fullAgy : t.fullOther(opt.label);
    return { shortLabel: t.permFull, detail, tone: "full_access" };
  }
  if (mode === "sandbox") {
    return { shortLabel: t.permSandbox, detail: t.sandboxDetail(opt.label), tone: "sandbox" };
  }
  if (opt.provider === "claude") return { shortLabel: t.permReview, detail: t.reviewClaude, tone: "approval" };
  if (opt.provider === "agy") return { shortLabel: t.permReadonly, detail: t.reviewAgy, tone: "readonly" };
  return { shortLabel: t.permReadonly, detail: t.sandbox(opt.label), tone: "readonly" };
}

const AGY_ARCH_PATH = [
  "M12 3.1",
  "C14.2 3.1 15.7 5.5 17.4 12.0",
  "C18.4 15.8 19.4 18.5 21.1 20.3",
  "C21.7 20.9 21.1 21.7 20.1 21.3",
  "C18.7 20.7 17.5 18.8 16.4 16.6",
  "C15.2 14.3 13.8 13.3 12.0 13.3",
  "C10.2 13.3 8.8 14.3 7.6 16.6",
  "C6.5 18.8 5.3 20.7 3.9 21.3",
  "C2.9 21.7 2.3 20.9 2.9 20.3",
  "C4.6 18.5 5.6 15.8 6.6 12.0",
  "C8.3 5.5 9.8 3.1 12.0 3.1Z",
].join(" ");

const AGY_GRADS: Array<[string, string, Array<[string, string, string?]>]> = [
  ["coral", "translate(14.8 4.8) scale(7.6 7.0)", [["0%", "#F65E44"], ["55%", "#F65E44", "0.72"], ["100%", "#F65E44", "0"]]],
  ["amber", "translate(11.2 3.6) scale(6.2 5.4)", [["0%", "#F8B133"], ["55%", "#F8B133", "0.65"], ["100%", "#F8B133", "0"]]],
  ["green", "translate(7.8 7.4) scale(6.4 6.2)", [["0%", "#36C25B", "0.92"], ["55%", "#36C25B", "0.48"], ["100%", "#36C25B", "0"]]],
  ["cyan", "translate(4.8 19.2) scale(6.8 6.8)", [["0%", "#62ACFF", "0.85"], ["100%", "#3E8CF9", "0"]]],
];

function AntigravityGlyph({ size }: { size: number }) {
  const uid = useId();
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className="shrink-0">
      <defs>
        <clipPath id={`${uid}-clip`}><path d={AGY_ARCH_PATH} /></clipPath>
        {AGY_GRADS.map(([k, tf, stops]) => (
          <radialGradient key={k} id={`${uid}-${k}`} cx="0" cy="0" r="1" gradientUnits="userSpaceOnUse" gradientTransform={tf}>
            {stops.map(([off, c, op]) => <stop key={off} offset={off} stopColor={c} stopOpacity={op} />)}
          </radialGradient>
        ))}
      </defs>
      <g clipPath={`url(#${uid}-clip)`}>
        <rect width="24" height="24" fill="#3E8CF9" />
        {["cyan", "green", "amber", "coral"].map((k) => <rect key={k} width="24" height="24" fill={`url(#${uid}-${k})`} />)}
      </g>
    </svg>
  );
}

const ClaudeGlyph = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="#D97757" aria-hidden="true" className="shrink-0">
    <path d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z" />
  </svg>
);

const OpenAiGlyph = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className="shrink-0">
    <path d="M22.2819 9.8211a5.9847 5.9847 0 0 0-.5157-4.9108 6.0462 6.0462 0 0 0-6.5098-2.9A6.0651 6.0651 0 0 0 4.9807 4.1818a5.9847 5.9847 0 0 0-3.9977 2.9 6.0462 6.0462 0 0 0 .7427 7.0966 5.98 5.98 0 0 0 .511 4.9107 6.051 6.051 0 0 0 6.5146 2.9001A5.9847 5.9847 0 0 0 13.2599 24a6.0557 6.0557 0 0 0 5.7718-4.2058 5.9894 5.9894 0 0 0 3.9977-2.9001 6.0557 6.0557 0 0 0-.7475-7.0729zm-9.022 12.6081a4.4755 4.4755 0 0 1-2.8764-1.0408l.1419-.0804 4.7783-2.7582a.7948.7948 0 0 0 .3927-.6813v-6.7369l2.02 1.1686a.071.071 0 0 1 .038.052v5.5826a4.504 4.504 0 0 1-4.4945 4.4944zm-9.6607-4.1254a4.4708 4.4708 0 0 1-.5346-3.0137l.142.0852 4.783 2.7582a.7712.7712 0 0 0 .7806 0l5.8428-3.3685v2.3324a.0804.0804 0 0 1-.0332.0615L9.74 19.9502a4.4992 4.4992 0 0 1-6.1408-1.6464zM2.3408 7.8956a4.485 4.485 0 0 1 2.3655-1.9728V11.6a.7664.7664 0 0 0 .3879.6765l5.8144 3.3543-2.0201 1.1685a.0757.0757 0 0 1-.071 0l-4.8303-2.7865A4.504 4.504 0 0 1 2.3408 7.872zm16.5963 3.8558L13.1038 8.364 15.1192 7.2a.0757.0757 0 0 1 .071 0l4.8303 2.7913a4.4944 4.4944 0 0 1-.6765 8.1042v-5.6772a.79.79 0 0 0-.407-.667zm2.0107-3.0231l-.142-.0852-4.7735-2.7818a.7759.7759 0 0 0-.7854 0L9.409 9.2297V6.8974a.0662.0662 0 0 1 .0284-.0615l4.8303-2.7866a4.4992 4.4992 0 0 1 6.6802 4.66zM8.3065 12.863l-2.02-1.1638a.0804.0804 0 0 1-.038-.0567V6.0742a4.4992 4.4992 0 0 1 7.3757-3.4537l-.142.0805L8.704 5.459a.7948.7948 0 0 0-.3927.6813zm1.0976-2.3654l2.602-1.4998 2.6069 1.4998v2.9994l-2.5974 1.4997-2.6067-1.4997Z" />
  </svg>
);

const OpenCodeGlyph = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className="shrink-0">
    <path fillRule="evenodd" clipRule="evenodd" d="M4 3h16v18H4V3Zm3.5 3.5v11h9v-11h-9Z" /><rect x="9.5" y="10.5" width="5" height="7" fillOpacity="0.45" />
  </svg>
);

function GeminiGlyph({ size }: { size: number }) {
  const gradId = useId();
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className="shrink-0">
      <defs><linearGradient id={gradId} x1="3" y1="3" x2="21" y2="21" gradientUnits="userSpaceOnUse"><stop offset="0%" stopColor="#1C7DF7" /><stop offset="52%" stopColor="#5E6AD2" /><stop offset="100%" stopColor="#A66BFF" /></linearGradient></defs>
      <path d="M12 1.5C12.8 7.5 16.5 11.2 22.5 12C16.5 12.8 12.8 16.5 12 22.5C11.2 16.5 7.5 12.8 1.5 12C7.5 11.2 11.2 7.5 12 1.5Z" fill={`url(#${gradId})`} />
    </svg>
  );
}

const CursorGlyph = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className="shrink-0">
    <path d="M12 2.5L20.5 7.4V16.6L12 21.5L3.5 16.6V7.4L12 2.5Z" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" />
    <path d="M12 2.5V12M12 12L20.5 7.4M12 12L3.5 7.4M12 12V21.5" stroke="currentColor" strokeWidth="1.5" strokeLinejoin="round" strokeOpacity="0.65" />
  </svg>
);

const PiGlyph = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className="shrink-0">
    <path d="M5 7.5H19M9.5 7.5V16.2C9.5 17.5 8.8 18.5 7.5 19M15 7.5V15.8C15 17.4 15.8 18.4 17.2 18.4C17.8 18.4 18.4 18.2 18.8 17.8" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" strokeLinejoin="round" />
  </svg>
);

export function ProviderIcon({ engine, provider, size = 16, className = "" }: { engine: string; provider: string; size?: number; className?: string }) {
  const wrap = (node: ReactNode, tone = "text-stone-900", sized = false) => (
    <span className={`inline-flex shrink-0 items-center justify-center ${tone} ${className}`} style={sized ? { width: size, height: size } : undefined}>{node}</span>
  );
  if (engine === "fast_brain") {
    if (provider === "anthropic") return <ClaudeGlyph size={size} />;
    if (provider === "gemini") return <GeminiGlyph size={size} />;
    if (provider === "openai_compatible") return wrap(<OpenAiGlyph size={size} />);
    return wrap(<Zap style={{ width: size - 1, height: size - 1 }} className="fill-amber-400/30" />, "text-amber-500", true);
  }
  const key = provider.trim().toLowerCase();
  if (key === "fast" || key === "fast_brain") return wrap(<Zap style={{ width: size - 1, height: size - 1 }} className="fill-amber-400/30" />, "text-amber-500", true);
  if (key === "agy" || key === "antigravity") return <AntigravityGlyph size={size} />;
  if (key === "claude" || key === "claudeagent") return <ClaudeGlyph size={size} />;
  if (key === "codex" || key === "openai_compatible") return wrap(<OpenAiGlyph size={size} />);
  if (key === "opencode") return wrap(<OpenCodeGlyph size={size} />);
  if (key === "cursor") return wrap(<CursorGlyph size={size} />);
  if (key === "pi" || key.startsWith("pi_")) return wrap(<PiGlyph size={size} />, "text-indigo-600");
  return <Cpu style={{ width: size, height: size }} className={`shrink-0 text-stone-500 ${className}`} />;
}
