import type { MouseEvent, ReactNode } from "react";
import { Ban, TriangleAlert, User, Users, X } from "lucide-react";
import type { DomainRegistry } from "../../domains";
import { tr, useT } from "../../i18n";
import type { DomainId, WechatChat } from "../../types";
import { cn } from "../../utils/cn";
import { isRegexPattern, patternError } from "../../utils/rules";
import { Tooltip } from "../ui";
import { chatKey, patternKey } from "./routing";
import type { RoutingOverview } from "./routingOverview";

type ChipTone = "plain" | "muted" | "warn";
export interface ChipInfo {
  /** Set for a picked chat. */
  chat?: WechatChat;
  /** Listed chats a keyword or regex matches; absent without a chat list. */
  count?: number;
  tone?: ChipTone; tooltip?: string;
}

const NAMES_SHOWN = 8;

/** What one chat-name entry of a workspace does with the chats listed now. */
export function describeChatPattern(value: string, workspace: DomainId, overview: RoutingOverview, registry: DomainRegistry): ChipInfo {
  const m = tr().wechat, r = m.routingRules;
  if (overview.chats.size === 0) return {};
  const names = (chats: WechatChat[]) => chats.slice(0, NAMES_SHOWN).map((c) => c.chat_name).join(m.privacy.listSep) + (chats.length > NAMES_SHOWN ? "…" : "");
  const hits = overview.hits.get(patternKey(value)) ?? [];
  const outcomeOf = (c: WechatChat) => overview.outcomes.get(chatKey(c.chat_name));

  const chat = overview.chats.get(chatKey(value));
  if (chat) {
    const outcome = outcomeOf(chat), others = hits.filter((c) => c !== chat);
    if (outcome?.ignored) return { chat, tone: "muted", tooltip: r.blacklisted };
    const reach = others.length > 0 ? r.alsoMatches(others.length, names(others)) : undefined;
    if (outcome && outcome.domain !== workspace) {
      return { chat, tone: "warn", tooltip: [m.picker.wonBy(outcome.matched ?? "", registry.labelOf(outcome.domain)), reach].filter(Boolean).join("\n") };
    }
    return { chat, tooltip: reach };
  }

  const count = hits.length;
  if (count === 0) return { count, tooltip: patternError(value) ?? r.noMatches };
  const matches = isRegexPattern(value) ? r.regexMatches(count, names(hits)) : r.matches(value, count, names(hits));
  const elsewhere = hits.map(outcomeOf).filter((o) => o && o.domain !== workspace);
  if (elsewhere.length < count) return { count, tooltip: matches };
  const labels = [...new Set(elsewhere.map((o) => registry.labelOf(o?.domain)))].join(m.privacy.listSep);
  const reason = count === 1 ? m.picker.wonBy(elsewhere[0]?.matched ?? "", labels) : r.allWonBy(labels);
  return { count, tone: "warn", tooltip: `${reason}\n${matches}` };
}

const TONE_CLS: Record<ChipTone, string> = {
  plain: "bg-white text-stone-700 shadow-[inset_0_0_0_1px_var(--color-stone-200)] hover:shadow-[inset_0_0_0_1px_var(--color-stone-300)]",
  muted: "bg-stone-50 text-stone-400 shadow-[inset_0_0_0_1px_var(--color-stone-200)]",
  warn: "bg-amber-50 text-amber-800 shadow-[inset_0_0_0_1px_var(--color-amber-300)]",
};
const REGEX_CLS = "font-mono text-violet-700 shadow-[inset_0_0_0_1px_var(--color-violet-200)]";
const INVALID_CLS = "bg-rose-50 font-mono text-rose-700 shadow-[inset_0_0_0_1px_var(--color-rose-300)]";

/** Whether a name is likely cut off by the chip's maximum width (a CJK character is about two Latin ones wide). */
const isLong = (text: string) => [...text].reduce((w, c) => w + (c.charCodeAt(0) > 0xff ? 2 : 1), 0) > 32;

function chipClass(value: string, tone: ChipTone): string {
  if (!isRegexPattern(value)) return TONE_CLS[tone];
  if (patternError(value) !== null) return INVALID_CLS;
  return tone === "warn" ? cn(TONE_CLS.warn, "font-mono") : cn("bg-violet-50", REGEX_CLS);
}

function chipIcon(chat: WechatChat | undefined, tone: ChipTone): ReactNode {
  if (tone === "warn") return <TriangleAlert className="h-3 w-3 shrink-0" aria-hidden />;
  if (tone === "muted") return <Ban className="h-3 w-3 shrink-0" aria-hidden />;
  if (!chat) return null;
  const Icon = chat.chat_type === "p2p" ? User : Users;
  return <Icon className="h-3 w-3 shrink-0 text-stone-400" aria-hidden />;
}

/** One entry of the routing rules: a picked chat, a keyword or a regex. */
export function RoutingChip({ value, info = {}, onRemove }: { value: string; info?: ChipInfo; onRemove: () => void }) {
  const t = useT();
  const re = isRegexPattern(value), text = re ? value.trim().slice(3) : value;
  const { chat, count, tone = "plain" } = info;

  function remove(e: MouseEvent<HTMLButtonElement>) {
    // From the keyboard, the focus goes on to the next chip instead of getting lost with this one.
    const chip = e.currentTarget.parentElement, next = chip?.nextElementSibling ?? chip?.previousElementSibling;
    if (e.detail === 0) (next?.matches("button") ? (next as HTMLElement) : next?.querySelector<HTMLElement>("button, input"))?.focus();
    onRemove();
  }
  return (
    <Tooltip content={[isLong(text) && text, info.tooltip].filter(Boolean).join("\n")} className="[overflow-wrap:anywhere]">
      <span data-routing-chip={value} className={cn("group/chip inline-flex h-6 min-w-0 items-center gap-1 rounded-md pl-2 pr-1 text-xs transition-[color,background-color,box-shadow] duration-150", re ? "max-w-[min(24rem,100%)]" : "max-w-[min(16rem,100%)]", chipClass(value, tone))}>
        {chipIcon(chat, tone)}
        {re && <span className="shrink-0 font-semibold opacity-50">re</span>}
        <span className="truncate">{text}</span>
        {count !== undefined && <span className="shrink-0 font-sans tabular-nums opacity-55">· {count}</span>}
        <button
          type="button" onClick={remove} aria-label={t.wechat.removeAria(value)}
          className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded opacity-35 transition duration-150 hover:text-rose-600 group-hover/chip:opacity-80 focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/40 [@media(hover:none)]:opacity-80"
        >
          <X className="h-3 w-3" />
        </button>
      </span>
    </Tooltip>
  );
}
