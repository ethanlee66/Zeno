import { formatModelDisplay } from "../ask/engineDisplay";

const PROSE_FENCE_LANGS = new Set(["", "text", "txt", "md", "markdown", "quote"]);

/** Extracts the cleanest reply-draft candidate from an assistant turn (dedicated section -> plain fence -> clean reply; null when pure code block). */
export function extractDraftCandidate(markdown: string): string | null {
  const cleaned = markdown
    .replace(/\n*(?:（已停止）|\(Stopped\))\s*$/i, "") // i18n-ignore: strips backend stop markers
    .trim();
  if (!cleaned) return null;

  const unwrapSection = (body: string): string => {
    const t = body.trim();
    const fence = t.match(/^```[a-zA-Z0-9_-]*\n([\s\S]*?)\n```$/);
    if (fence) return fence[1].trim();
    const lines = t.split("\n");
    if (lines.length > 0 && lines.every((l) => !l.trim() || l.trim().startsWith(">"))) {
      return lines.map((l) => l.trim().replace(/^>\s?/, "")).join("\n").trim();
    }
    return t;
  };

  const headingRe = /^#{1,4}\s*(?:回复草稿|对外回复草稿|草稿建议|建议回复|Reply\s+draft|Suggested\s+reply)\s*$/im; // i18n-ignore: matches AI markdown headings
  const hm = headingRe.exec(cleaned);
  if (hm) {
    const after = cleaned.slice(hm.index + hm[0].length).replace(/^\s+/, "");
    const nextHeading = after.search(/^#{1,4}\s+/m);
    const section = (nextHeading >= 0 ? after.slice(0, nextHeading) : after).trim();
    if (section) return unwrapSection(section) || null;
  }

  const wholeFence = cleaned.match(/^```([a-zA-Z0-9_+-]*)\n([\s\S]*?)\n```$/);
  if (wholeFence) {
    const lang = (wholeFence[1] || "").toLowerCase();
    if (!PROSE_FENCE_LANGS.has(lang)) return null;
    return wholeFence[2].trim() || null;
  }

  const fences = Array.from(cleaned.matchAll(/```([a-zA-Z0-9_+-]*)\n([\s\S]*?)\n```/g));
  if (fences.length === 1) {
    const lang = (fences[0][1] || "").toLowerCase();
    if (PROSE_FENCE_LANGS.has(lang)) {
      const inner = fences[0][2].trim();
      if (inner) return inner;
    }
  }

  return cleaned;
}

export function cleanOwnerPrompt(raw: string): string {
  const zhMatch = raw.match(/^主人针对本条待办[^\n]*的当前指令：\n([\s\S]*?)\n\n（提示：当前会话已挂载/); // i18n-ignore: matches backend prompt wrapper
  if (zhMatch) return zhMatch[1].trim();
  const enMatch = raw.match(/^Owner instruction for this todo[^\n]*:\n([\s\S]*?)\n\n\(Note: `zeno-mcp` is bound/);
  if (enMatch) return enMatch[1].trim();
  return raw;
}

export function stripAttachmentDisplayTag(raw: string): string {
  return raw
    .replace(/\n+\[(?:附件：|Attachments:\s*)[^\]]+\]\s*$/u, "") // i18n-ignore: strips redundant backend attachment tag when chips render
    .replace(/^\[(?:附件：|Attachments:\s*)[^\]]+\]\s*$/u, "") // i18n-ignore: strips standalone attachment tag when chips render
    .trim();
}

export function formatRunnerShort(provider: string, model: string): string {
  if (model.trim()) return formatModelDisplay(model).short;
  const p = provider.trim().toLowerCase();
  if (p === "fast" || p === "fast_brain") return "Fast Brain";
  if (p === "agy" || p === "antigravity") return "Antigravity";
  if (p === "claude" || p === "claudeagent") return "Claude";
  if (p === "codex") return "Codex";
  if (p === "opencode") return "OpenCode";
  return provider;
}
