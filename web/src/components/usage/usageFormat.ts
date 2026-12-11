import { tr } from "../../i18n";

export type UsageMetric = "cost" | "tokens";

const UNITS: Array<[number, string]> = [[1e3, "K"], [1e6, "M"], [1e9, "B"], [1e12, "T"]];

export function fmtCompact(v: number): string {
  if (!Number.isFinite(v) || v === 0) return "0";
  const abs = Math.abs(v);
  if (abs < 1000) return String(Math.round(v * 100) / 100);
  for (let i = UNITS.length - 1; i >= 0; i--) {
    const [unit, suffix] = UNITS[i];
    if (abs < unit) continue;
    if (Math.abs(Number((v / unit).toPrecision(3))) >= 1000 && i < UNITS.length - 1) {
      const [nextUnit, nextSuffix] = UNITS[i + 1];
      return `${(v / nextUnit).toPrecision(3)}${nextSuffix}`;
    }
    return `${(v / unit).toPrecision(3)}${suffix}`;
  }
  return String(v);
}

export const fmtCount = (v: number): string => Math.round(v).toLocaleString("en-US");
export const fmtUsd = (v: number): string =>
  v > 0 && v < 0.01 ? "<US$0.01" : `US$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
export const fmtUsdAxis = (v: number): string =>
  v === 0 ? "0" : v >= 1000 ? `US$${fmtCompact(v)}` : `US$${v < 10 ? Number(v.toFixed(2)) : Math.round(v)}`;
export const fmtPct = (ratio: number): string => (Number.isFinite(ratio) ? `${(ratio * 100).toFixed(1)}%` : "0.0%");

export function bucketLabel(bucket: string, full = false): string {
  const m = bucket.match(/^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}))?$/);
  if (!m) return bucket;
  const day = tr().usage.dayLabel(Number(m[2]), Number(m[3]));
  return m[4] === undefined ? day : full ? `${day} ${m[4]}:00` : `${m[4]}:00`;
}

/** Known run kinds, in display order (labels live in the `usage.kinds` dictionary). */
export const KIND_ORDER = ["chat", "triage", "triage_fallback", "preexec", "probe"];
export const kindLabel = (kind: string): string => tr().usage.kinds[kind] ?? (kind || tr().usage.unknownKind);

const PROVIDER_NAMES: Record<string, string> = {
  claude: "Claude Code", claudeagent: "Claude Code", agy: "Antigravity", antigravity: "Antigravity",
  codex: "Codex", opencode: "OpenCode", cursor: "Cursor",
  anthropic: "Anthropic API", gemini: "Gemini API", openai: "OpenAI", ollama: "Ollama",
};
const PROVIDER_COLORS: Record<string, string> = {
  claude: "#d97757", claudeagent: "#d97757", anthropic: "#d97757",
  agy: "#8b7cf6", antigravity: "#8b7cf6", codex: "#1c1917",
  openai: "#0d9488", openai_compatible: "#0d9488", gemini: "#4f8ff7",
};

export const providerName = (p: string): string => {
  const key = p.trim().toLowerCase(), t = tr().usage;
  return PROVIDER_NAMES[key] ?? t.providers[key] ?? (p || t.unknownProvider);
};
export const providerColor = (p: string): string => PROVIDER_COLORS[p.trim().toLowerCase()] ?? "#a8a29e";
