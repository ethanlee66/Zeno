import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowUpDown, Info, Plus, Search, Trash2 } from "lucide-react";
import { useT } from "../../i18n";
import { compareText } from "../../i18n/format";
import type { RecentChat, RulesPolicy } from "../../types";
import { isRegexPattern, matchPattern, patternError } from "../../utils/rules";
import { FieldError } from "../FormBits";
import { Badge, Button, Input, SegmentedControl, Select, Switch, Tooltip, type SelectOption } from "../ui";
import { ChatPicker } from "./ChatPicker";
import { PatternChip, type ConfirmFn, type WechatFieldError } from "./shared";
import type { ChatDirectory } from "./useChatDirectory";

export interface PrivacyFocusRequest { pattern: string; seq: number; }
type BlacklistFilter = "all" | "mention" | "regex";
type BlacklistSort = "default" | "mention" | "alpha";

const IGNORE_FLAGS: Array<{ key: "ignore_official_accounts" | "ignore_filehelper" | "ignore_system_messages"; label: "ignoreOfficial" | "ignoreFilehelper" | "ignoreSystem" }> = [
  { key: "ignore_official_accounts", label: "ignoreOfficial" },
  { key: "ignore_filehelper", label: "ignoreFilehelper" },
  { key: "ignore_system_messages", label: "ignoreSystem" },
];
const SORT_LABELS: Record<BlacklistSort, "sortDefault" | "sortMention" | "sortAlpha"> = {
  default: "sortDefault",
  mention: "sortMention",
  alpha: "sortAlpha",
};
const SORT_CYCLE: Record<BlacklistSort, BlacklistSort> = {
  default: "mention",
  mention: "alpha",
  alpha: "default",
};

export function PrivacyEditor({ policy, onChange, recentChats, directory, confirm, error, focusRequest }: {
  policy: RulesPolicy; onChange: (p: RulesPolicy) => void; recentChats: RecentChat[]; directory: ChatDirectory;
  confirm: ConfirmFn; error: WechatFieldError | null; focusRequest?: PrivacyFocusRequest | null;
}) {
  const t = useT();
  const m = t.wechat.privacy;
  const redactionOptions: SelectOption<RulesPolicy["redaction_mode"]>[] = [
    { value: "none", label: m.redactionOff },
    { value: "standard", label: m.redactionStandard },
    { value: "strict", label: m.redactionStrict },
  ];
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState<BlacklistFilter>("all");
  const [sortMode, setSortMode] = useState<BlacklistSort>("default");
  const [highlighted, setHighlighted] = useState<{ pattern: string; kind: "locate" | "added" } | null>(null);

  const listRef = useRef<HTMLDivElement>(null);
  const highlightTimerRef = useRef<number | null>(null);

  const errOn = (f: string) => !!error && error.field === `policy.${f}`;
  const listErr = errOn("deny_chats") || errOn("mention_only_chats");

  const mentionSet = useMemo(() => new Set(policy.mention_only_chats), [policy.mention_only_chats]);
  const counts = useMemo(() => {
    let mention = 0, regex = 0;
    for (const p of policy.deny_chats) {
      if (mentionSet.has(p)) mention++;
      if (isRegexPattern(p)) regex++;
    }
    return { all: policy.deny_chats.length, mention, regex };
  }, [policy.deny_chats, mentionSet]);

  useEffect(() => () => { if (highlightTimerRef.current) window.clearTimeout(highlightTimerRef.current); }, []);

  const locatePattern = useCallback((pattern: string, kind: "locate" | "added" = "locate") => {
    setSearch("");
    setFilter("all");
    setHighlighted({ pattern, kind });
    if (highlightTimerRef.current) window.clearTimeout(highlightTimerRef.current);
    highlightTimerRef.current = window.setTimeout(() => setHighlighted(null), 2600);
    window.requestAnimationFrame(() => {
      window.requestAnimationFrame(() => {
        const container = listRef.current;
        if (!container) return;
        const rows = container.querySelectorAll<HTMLElement>("[data-deny-pattern]");
        for (const row of rows) {
          if (row.dataset.denyPattern === pattern) {
            row.scrollIntoView({ block: "center", behavior: "smooth" });
            break;
          }
        }
      });
    });
  }, []);

  useEffect(() => {
    if (focusRequest?.pattern) locatePattern(focusRequest.pattern, "locate");
  }, [focusRequest, locatePattern]);

  const visibleItems = useMemo(() => {
    const q = search.trim().toLowerCase();
    const filtered = policy.deny_chats.filter((p) => {
      if (filter === "mention" && !mentionSet.has(p)) return false;
      if (filter === "regex" && !isRegexPattern(p)) return false;
      if (q && !p.toLowerCase().includes(q)) return false;
      return true;
    });
    if (sortMode === "default") return filtered;
    const copy = [...filtered];
    if (sortMode === "mention") {
      copy.sort((a, b) => Number(mentionSet.has(b)) - Number(mentionSet.has(a)));
    } else if (sortMode === "alpha") {
      copy.sort((a, b) => compareText(a, b));
    }
    return copy;
  }, [policy.deny_chats, filter, search, sortMode, mentionSet]);

  function add(raw: string) {
    const v = raw.trim();
    if (!v) return;
    const dup = policy.deny_chats.find((d) => d.trim().toLowerCase() === v.toLowerCase());
    if (dup) {
      locatePattern(dup, "locate");
      return;
    }
    if (patternError(v)) return;
    onChange({ ...policy, deny_chats: [...policy.deny_chats, v] });
    locatePattern(v, "added");
  }

  async function remove(p: string) {
    if (!(await confirm({ title: m.removeTitle, description: m.removeDesc(p), confirmText: m.removeConfirm, tone: "danger" }))) return;
    onChange({ ...policy, deny_chats: policy.deny_chats.filter((x) => x !== p), mention_only_chats: policy.mention_only_chats.filter((x) => x !== p) });
  }

  const setMention = (p: string, on: boolean) => {
    const rest = policy.mention_only_chats.filter((x) => x !== p);
    onChange({ ...policy, mention_only_chats: on ? [...rest, p] : rest });
  };

  const isFiltered = Boolean(search.trim()) || filter !== "all";
  const searchTrim = search.trim();
  const canQuickAddFromSearch = Boolean(searchTrim) && filter === "all" && visibleItems.length === 0 && !patternError(searchTrim);

  return (
    <div className="grid grid-cols-1 gap-4 lg:grid-cols-[minmax(0,1fr)_250px]">
      <div className="min-w-0 space-y-2.5">
        {/* Top search + filter + sort bar */}
        <div className="flex flex-wrap items-center gap-2">
          <Input
            size="sm" leftIcon={<Search className="h-3.5 w-3.5" />} clearable
            value={search} onChange={(e) => setSearch(e.target.value)} onClear={() => setSearch("")}
            placeholder={m.searchPlaceholder(counts.all)} aria-label={m.searchAria}
            wrapperClassName="min-w-[180px] flex-1"
          />
          <SegmentedControl
            value={filter} onChange={setFilter}
            options={[
              { value: "all", label: m.filterAll, count: counts.all },
              { value: "mention", label: m.filterMention, count: counts.mention, tooltip: m.filterMentionTip },
              { value: "regex", label: m.filterRegex, count: counts.regex, tooltip: m.filterRegexTip },
            ]}
          />
          <Tooltip content={m.sortTip}>
            <Button variant="secondary" size="sm" onClick={() => setSortMode((m) => SORT_CYCLE[m])} className="h-8 text-stone-600">
              <ArrowUpDown className="h-3 w-3 text-stone-400" />
              {m[SORT_LABELS[sortMode]]}
            </Button>
          </Tooltip>
        </div>

        {/* Blacklist table with sticky header */}
        <div
          ref={listRef}
          className={`max-h-[380px] overflow-y-auto rounded-lg bg-white ring-1 ${listErr ? "ring-rose-300" : "ring-stone-200"}`}
          aria-invalid={listErr || undefined}
          tabIndex={listErr ? -1 : undefined}
        >
          <div className="sticky top-0 z-10 grid grid-cols-[minmax(0,1fr)_84px_40px] items-center gap-2 border-b border-stone-200/80 bg-stone-50 px-3 py-1.5 text-xs font-medium text-stone-500">
            <div className="flex items-center gap-1.5 truncate">
              <span>{m.colChat}</span>
              {isFiltered && <span className="font-normal text-stone-400">{m.showing(visibleItems.length, counts.all)}</span>}
            </div>
            <div className="flex items-center justify-center gap-1">
              <span>{m.colMention}</span>
              <Tooltip content={m.mentionHelp}>
                <span tabIndex={0} role="note" aria-label={m.mentionHelp} className="inline-flex text-stone-400">
                  <Info className="h-3 w-3" aria-hidden />
                </span>
              </Tooltip>
            </div>
            <div className="text-right">{m.colRemove}</div>
          </div>

          {policy.deny_chats.length === 0 ? (
            <div className="px-3 py-8 text-center text-xs text-stone-400">{m.empty}</div>
          ) : visibleItems.length === 0 ? (
            <div className="flex flex-col items-center justify-center gap-2 px-3 py-8 text-center text-xs text-stone-400">
              <span>{searchTrim ? m.notFound(searchTrim) : m.noneForFilter}</span>
              <div className="flex items-center gap-2">
                {canQuickAddFromSearch && (
                  <Button variant="secondary" size="xs" onClick={() => add(searchTrim)}>
                    <Plus className="h-3 w-3" />{m.quickAdd(searchTrim)}
                  </Button>
                )}
                {isFiltered && (
                  <Button variant="ghost" size="xs" onClick={() => { setSearch(""); setFilter("all"); }}>
                    {m.viewAll(counts.all)}
                  </Button>
                )}
              </div>
            </div>
          ) : (
            <div className="divide-y divide-stone-100">
              {visibleItems.map((p) => {
                const mentionOn = mentionSet.has(p);
                const isHit = highlighted?.pattern === p;
                const matchedChats = recentChats.length > 0 ? recentChats.filter((c) => matchPattern(p, c.chat_name)) : [];
                const hitPreview = matchedChats.slice(0, 8).map((c) => c.chat_name).join(m.listSep) + (matchedChats.length > 8 ? m.hitMore(matchedChats.length) : "");
                return (
                  <div
                    key={p}
                    data-deny-pattern={p}
                    className={`grid grid-cols-[minmax(0,1fr)_84px_40px] items-center gap-2 px-3 py-1.5 transition-colors ${
                      isHit
                        ? "bg-amber-50/90 shadow-[inset_0_0_0_1px_var(--color-amber-300)]"
                        : mentionOn
                          ? "bg-violet-50/35 hover:bg-violet-50/60"
                          : "hover:bg-stone-50/70"
                    }`}
                  >
                    <div className="flex min-w-0 items-center gap-1.5">
                      <PatternChip value={p} />
                      {mentionOn && <Badge tone="violet">{m.mentionBadge}</Badge>}
                      {isHit && <Badge tone="warn">{highlighted.kind === "added" ? m.justAdded : m.located}</Badge>}
                      {matchedChats.length > 1 && (
                        <Tooltip content={m.hitTip(hitPreview)}>
                          <span className="shrink-0 cursor-help text-xs text-stone-400 underline decoration-stone-300 decoration-dotted underline-offset-2">
                            {m.hitCount(matchedChats.length)}
                          </span>
                        </Tooltip>
                      )}
                    </div>
                    <div className="flex justify-center">
                      <Switch
                        checked={mentionOn}
                        onCheckedChange={(v) => setMention(p, v)}
                        aria-label={m.mentionAria(p)}
                      />
                    </div>
                    <div className="flex justify-end">
                      <Tooltip content={m.removeTip}>
                        <Button variant="danger-ghost" size="icon-xs" onClick={() => void remove(p)} aria-label={m.removeAria(p)}>
                          <Trash2 className="h-3.5 w-3.5" />
                        </Button>
                      </Tooltip>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
        {listErr && <FieldError message={error?.message} />}

        <ChatPicker label={m.pick} list={policy.deny_chats} directory={directory} onAdd={add} onRemove={remove} triggerClassName="h-8 w-full justify-center rounded-lg" />
      </div>

      {/* Right sidebar: global privacy rules & concise explanation */}
      <div className="space-y-4 rounded-xl border border-stone-200/80 bg-stone-50/50 p-3.5 text-xs lg:self-start">
        <div>
          <span className="mb-1.5 block text-xs font-semibold text-stone-700">{m.redactionLabel}</span>
          <Select
            value={policy.redaction_mode}
            onValueChange={(v) => onChange({ ...policy, redaction_mode: v })}
            options={redactionOptions}
            aria-label={m.redactionLabel}
            triggerClassName={`w-full ${errOn("redaction_mode") ? "border-rose-300" : ""}`}
          />
          {errOn("redaction_mode") && <FieldError message={error?.message} className="mt-1" />}
        </div>

        <div className="space-y-2.5 border-t border-stone-200/70 pt-3">
          <span className="block text-xs font-semibold text-stone-700">{m.autoIgnore}</span>
          {IGNORE_FLAGS.map((f) => (
            <div key={f.key}>
              <Switch checked={policy[f.key]} onCheckedChange={(v) => onChange({ ...policy, [f.key]: v })} label={m[f.label]} />
            </div>
          ))}
        </div>

        <div className="space-y-1 border-t border-stone-200/70 pt-3 leading-relaxed text-stone-500">
          <div className="font-medium text-stone-600">{m.rulesTitle}</div>
          <p>{m.rulesHidden}</p>
          <p>{m.rulesMatch(<code className="font-mono text-violet-600">re:</code>)}</p>
        </div>
      </div>
    </div>
  );
}
