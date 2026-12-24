import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { motion } from "motion/react";
import { Check, RotateCcw, Search, Star, X } from "lucide-react";
import { useT } from "../i18n";
import { readJsonStorage, writeJsonStorage } from "../utils/common";
import { SPRING_SNAPPY } from "../utils/motion";
import { Popover, PopoverContent, Tooltip } from "./ui";
import { EffortSlider, type EffortSliderProps } from "./ask/EffortSlider";
import { ProviderIcon } from "./ask/engineDisplay";

const FAVORITES_TAB = "__favorites__";
const isMacPlatform = () =>
  typeof navigator === "undefined" || /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent || "");

/** Keeps the active provider tab visible when the strip is wider than the popover. */
const revealTab = (el: HTMLButtonElement | null) => el?.scrollIntoView({ block: "nearest", inline: "nearest" });

/** One "use the default" choice at the bottom of the picker. */
export function FollowDefaultRow({ label, active, onPick }: { label: string; active: boolean; onPick: () => void }) {
  return (
    <button
      type="button" aria-pressed={active} onClick={onPick}
      className={`flex h-8 w-full min-w-0 items-center gap-2 rounded-lg px-2 text-left text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 ${active ? "text-stone-900" : "text-stone-600 hover:bg-pill hover:text-stone-900"}`}
    >
      {active ? <Check className="h-3.5 w-3.5 shrink-0 text-brand" strokeWidth={2.25} /> : <RotateCcw className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
      <span className="truncate font-medium">{label}</span>
    </button>
  );
}

export interface ModelPickerTab {
  id: string; label: string; tooltip: string; engine: "local_cli" | "fast_brain"; provider: string; isCurrent: boolean;
}

export interface ModelPickerRow<T = unknown> {
  key: string; tabId: string; engine: "local_cli" | "fast_brain"; provider: string;
  label: string; title: string; providerTag: string; isDefaultBadge?: boolean; searchText: string; data: T;
}

export interface ModelPickerPopoverProps<T> {
  open: boolean;
  onOpenChange: (next: boolean) => void;
  favoritesKey: string;
  tabs: ModelPickerTab[];
  rows: ModelPickerRow<T>[];
  preferredTabId: string;
  selectedRowKey: string;
  onPickRow: (row: ModelPickerRow<T>, closeAfter: boolean) => void;
  trigger: ReactNode;
  align?: "start" | "end";
  side?: "top" | "bottom";
  sideOffset?: number;
  widthClass?: string;
  railAriaLabel: string;
  searchPlaceholder: string;
  searchAriaLabel: string;
  listAriaLabel: string;
  emptySearchHint: string;
  emptyTabHint?: string;
  /** Status of the active provider (version, install state); the tab strip already names it. */
  renderTabHeader?: (tabId: string) => ReactNode;
  renderListFooter?: (tabId: string) => ReactNode;
  /** null: no effort to set here; `noEffortHint` says why. */
  effort: EffortSliderProps | null;
  noEffortHint: string;
  footer?: ReactNode;
}

export function ModelPickerPopover<T>(p: ModelPickerPopoverProps<T>) {
  const {
    open, onOpenChange, favoritesKey, tabs, rows, preferredTabId, selectedRowKey, onPickRow, trigger,
    align = "end", side = "top", sideOffset = 8, widthClass = "w-[380px]",
  } = p;
  const tm = useT().misc.modelPicker;
  const emptyTabHint = p.emptyTabHint ?? tm.emptyTab;

  const [activeTab, setActiveTab] = useState("");
  const [search, setSearch] = useState("");
  const [highlightIdx, setHighlightIdx] = useState(0);
  const [favorites, setFavorites] = useState<string[]>(() => {
    const raw = readJsonStorage<unknown>(favoritesKey, []);
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === "string") : [];
  });
  const [burstKey, setBurstKey] = useState<string | null>(null);
  const burstTimerRef = useRef<number | null>(null);
  useEffect(() => () => { if (burstTimerRef.current) window.clearTimeout(burstTimerRef.current); }, []);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const rowRefs = useRef<Array<HTMLDivElement | null>>([]);
  const isMac = useMemo(isMacPlatform, []);
  const shortcutPrefix = isMac ? "⌘" : "⌃";

  const rowByKey = useMemo(() => new Map(rows.map((r) => [r.key, r])), [rows]);
  const validFavKeys = useMemo(() => favorites.filter((k) => rowByKey.has(k)), [favorites, rowByKey]);
  const favSet = useMemo(() => new Set(validFavKeys), [validFavKeys]);

  const effectiveTab = useMemo(() => {
    if (tabs.length === 0) return "";
    if (activeTab === FAVORITES_TAB || tabs.some((t) => t.id === activeTab)) return activeTab;
    return tabs.some((t) => t.id === preferredTabId) ? preferredTabId : tabs[0].id;
  }, [tabs, activeTab, preferredTabId]);

  const trimmedQuery = search.trim().toLowerCase();
  const isSearching = trimmedQuery.length > 0;

  const visibleRows = useMemo(() => {
    if (tabs.length === 0) return [];
    if (isSearching) return rows.filter((r) => r.searchText.includes(trimmedQuery));
    if (effectiveTab === FAVORITES_TAB) return validFavKeys.map((k) => rowByKey.get(k)).filter((r): r is ModelPickerRow<T> => Boolean(r));
    return rows.filter((r) => r.tabId === effectiveTab);
  }, [tabs.length, isSearching, rows, trimmedQuery, effectiveTab, validFavKeys, rowByKey]);

  const selectedKeyRef = useRef(selectedRowKey);
  selectedKeyRef.current = selectedRowKey;
  const visibleRowsRef = useRef(visibleRows);
  visibleRowsRef.current = visibleRows;

  const toggleFavorite = useCallback((key: string) => {
    setFavorites((prev) => {
      const adding = !prev.includes(key);
      const next = adding ? [...prev, key] : prev.filter((k) => k !== key);
      writeJsonStorage(favoritesKey, next);
      if (adding) {
        setBurstKey(key);
        if (burstTimerRef.current) window.clearTimeout(burstTimerRef.current);
        burstTimerRef.current = window.setTimeout(() => setBurstKey(null), 460);
      }
      return next;
    });
  }, [favoritesKey]);

  useEffect(() => {
    if (!open) return;
    const list = visibleRowsRef.current;
    rowRefs.current.length = list.length;
    const selIdx = list.findIndex((r) => r.key === selectedKeyRef.current);
    setHighlightIdx(selIdx >= 0 ? selIdx : 0);
  }, [open, effectiveTab, trimmedQuery]);

  useEffect(() => {
    rowRefs.current.length = visibleRows.length;
    setHighlightIdx((prev) => (visibleRows.length === 0 ? 0 : Math.min(prev, visibleRows.length - 1)));
  }, [visibleRows.length]);

  useEffect(() => { if (open) rowRefs.current[highlightIdx]?.scrollIntoView({ block: "nearest" }); }, [open, highlightIdx]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      const mod = isMac ? e.metaKey && !e.ctrlKey && !e.altKey : e.ctrlKey && !e.metaKey && !e.altKey;
      if (!mod || e.shiftKey || e.key < "1" || e.key > "9") return;
      const row = visibleRows[Number(e.key) - 1];
      if (!row) return;
      e.preventDefault(); e.stopPropagation();
      onPickRow(row, true);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, isMac, visibleRows, onPickRow]);

  const switchTab = (id: string) => { setSearch(""); setActiveTab(id); searchInputRef.current?.focus(); };
  const handleSearchKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!visibleRows.length) return;
      e.preventDefault();
      setHighlightIdx((i) => (i + (e.key === "ArrowDown" ? 1 : -1) + visibleRows.length) % visibleRows.length);
    } else if (e.key === "Enter" && visibleRows[highlightIdx]) {
      e.preventDefault();
      onPickRow(visibleRows[highlightIdx], true);
    } else if (e.key === "Escape" && search) {
      e.preventDefault(); e.stopPropagation(); setSearch("");
    }
  };

  const tabPillId = useId();
  const renderTab = (tab: { id: string; label: string; tooltip: string; icon: ReactNode; isCurrent?: boolean }) => {
    const active = !isSearching && effectiveTab === tab.id;
    return (
      <Tooltip key={tab.id} side="top" content={tab.tooltip}>
        <button
          ref={active ? revealTab : undefined} type="button" aria-label={tab.label} aria-pressed={active} onClick={() => switchTab(tab.id)}
          className={`relative flex h-7 shrink-0 items-center justify-center gap-1.5 rounded-lg transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 ${active ? "px-2.5 text-stone-900" : "w-8 text-stone-600 hover:bg-pill"}`}
        >
          {active && <motion.span layoutId={`model-tab-${tabPillId}`} transition={SPRING_SNAPPY} aria-hidden="true" className="absolute inset-0 rounded-lg bg-pill-hover" />}
          <span className="relative flex items-center">{tab.icon}</span>
          {active && <span className="relative text-xs font-medium whitespace-nowrap">{tab.label}</span>}
          {!active && tab.isCurrent && <span aria-hidden="true" className="absolute right-0.5 top-0.5 size-1.5 rounded-full bg-brand" />}
        </button>
      </Tooltip>
    );
  };
  const STAR_SPARK_DEGS = [0, 60, 120, 180, 240, 300];

  return (
    <Popover open={open} onOpenChange={(next) => { if (next) { setSearch(""); if (preferredTabId) setActiveTab(preferredTabId); } onOpenChange(next); }}>
      {trigger}
      <PopoverContent
        align={align} side={side} sideOffset={sideOffset}
        onOpenAutoFocus={(e) => { e.preventDefault(); searchInputRef.current?.focus(); }}
        className={`${widthClass} flex max-h-[var(--radix-popover-content-available-height)] max-w-[calc(100vw-24px)] flex-col overflow-hidden rounded-[14px] border border-border-default bg-card p-0 text-stone-900 shadow-float-card`}
      >
        <div className="flex h-10 shrink-0 items-center gap-2 border-b border-border-subtle px-3 transition-colors focus-within:border-border-strong">
          <Search className="h-[15px] w-[15px] shrink-0 text-stone-400" />
          <input
            ref={searchInputRef} type="text" value={search} onChange={(e) => setSearch(e.target.value)} onKeyDown={handleSearchKeyDown}
            placeholder={p.searchPlaceholder} aria-label={p.searchAriaLabel}
            className="min-w-0 flex-1 bg-transparent text-sm text-stone-900 placeholder:text-stone-400 focus-visible:outline-none"
          />
          {search && (
            <button type="button" aria-label={tm.clearSearch} onClick={() => { setSearch(""); searchInputRef.current?.focus(); }} className="flex size-5 shrink-0 items-center justify-center rounded text-stone-400 transition hover:bg-pill hover:text-stone-700">
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>

        <nav aria-label={p.railAriaLabel} className="shrink-0 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
          <div className="flex w-max min-w-full items-center gap-0.5 px-2 pt-2 pb-1">
            {tabs.map((tab) => renderTab({ ...tab, icon: <ProviderIcon engine={tab.engine} provider={tab.provider} size={16} /> }))}
            <span className="ml-auto" />
            {renderTab({
              id: FAVORITES_TAB, label: tm.favorites,
              tooltip: validFavKeys.length > 0 ? tm.favoritesCount(validFavKeys.length) : tm.favorites,
              icon: <Star className="h-[15px] w-[15px]" />,
            })}
          </div>
        </nav>

        {!isSearching && effectiveTab !== FAVORITES_TAB && p.renderTabHeader?.(effectiveTab)}

        <div role="listbox" aria-label={p.listAriaLabel} className="h-[190px] min-h-20 shrink overflow-y-auto px-2 pt-1 pb-2">
          {visibleRows.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center px-4 text-center">
              {isSearching ? (
                <><Search className="mb-1.5 h-5 w-5 text-stone-300" /><p className="text-sm font-medium text-stone-500">{tm.noMatch}</p><p className="mt-0.5 text-xs text-stone-400">{p.emptySearchHint}</p></>
              ) : effectiveTab === FAVORITES_TAB ? (
                <><Star className="mb-1.5 h-5 w-5 text-stone-300" /><p className="text-sm font-medium text-stone-500">{tm.noFavorites}</p><p className="mt-0.5 text-xs text-stone-400">{tm.favoritesHint}</p></>
              ) : (
                <p className="text-xs text-stone-400">{emptyTabHint}</p>
              )}
            </div>
          ) : (
            <div className="space-y-0.5">
              {visibleRows.map((row, idx) => {
                const selected = row.key === selectedRowKey;
                const highlighted = idx === highlightIdx;
                const favorited = favSet.has(row.key);
                const showTag = isSearching || effectiveTab === FAVORITES_TAB;
                return (
                  <div
                    key={row.key} ref={(el) => { rowRefs.current[idx] = el; }} role="option" aria-selected={selected}
                    onMouseEnter={() => setHighlightIdx(idx)} onClick={() => onPickRow(row, false)}
                    className={`group/row flex h-8 cursor-pointer items-center gap-2 rounded-lg pr-1.5 pl-2.5 transition-colors ${highlighted ? "bg-pill-hover" : selected ? "bg-pill" : ""}`}
                  >
                    {showTag && <ProviderIcon engine={row.engine} provider={row.provider} size={16} />}
                    <span className={`truncate text-sm text-stone-900 ${selected ? "font-medium" : ""}`} title={row.title}>{row.label}</span>
                    {(row.isDefaultBadge || showTag) && (
                      <span className="shrink-0 text-xs text-stone-500">
                        {[showTag ? row.providerTag : null, row.isDefaultBadge ? tm.default : null].filter(Boolean).join(" · ")}
                      </span>
                    )}
                    <span className="ml-auto flex shrink-0 items-center gap-1">
                      <Tooltip content={favorited ? tm.unfavorite : tm.favorite} side="top">
                        <button
                          type="button" aria-label={favorited ? tm.unfavorite : tm.favorite}
                          onClick={(e) => { e.stopPropagation(); toggleFavorite(row.key); }}
                          className={`relative flex size-6 items-center justify-center rounded-md transition hover:text-stone-900 focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 ${
                            favorited || highlighted ? "text-stone-500" : "text-stone-400 opacity-0 group-hover/row:opacity-100"
                          }`}
                        >
                          <Star className={`h-[14px] w-[14px] transition-colors ${favorited ? "fill-amber-400 text-amber-500" : ""} ${burstKey === row.key ? "zeno-star-pop" : ""}`} />
                          {burstKey === row.key && STAR_SPARK_DEGS.map((deg) => (
                            <span
                              key={deg}
                              aria-hidden="true"
                              className="zeno-star-spark pointer-events-none absolute top-1/2 left-1/2 size-1 rounded-full bg-amber-400"
                              style={{ "--spark-deg": `${deg}deg` } as CSSProperties}
                            />
                          ))}
                        </button>
                      </Tooltip>
                      <span className="flex w-6 items-center justify-center text-xs text-stone-500 tabular-nums">
                        {selected ? <Check className="h-4 w-4 text-brand" strokeWidth={2.25} /> : highlighted && idx < 9 ? <kbd className="font-sans">{shortcutPrefix}{idx + 1}</kbd> : null}
                      </span>
                    </span>
                  </div>
                );
              })}
            </div>
          )}
          {!isSearching && effectiveTab !== FAVORITES_TAB && p.renderListFooter?.(effectiveTab)}
        </div>

        <div className="shrink-0 border-t border-border-subtle">
          {p.effort ? <EffortSlider {...p.effort} /> : <p className="px-3 py-2.5 text-xs text-stone-500">{p.noEffortHint}</p>}
        </div>
        {p.footer && <div className="shrink-0 border-t border-border-subtle p-1">{p.footer}</div>}
      </PopoverContent>
    </Popover>
  );
}
