import { useCallback, useEffect, useId, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { motion } from "motion/react";
import { Check, Search, Star, X } from "lucide-react";
import { useT } from "../i18n";
import { readJsonStorage, writeJsonStorage } from "../utils/common";
import { SPRING_SNAPPY } from "../utils/motion";
import { Popover, PopoverContent, Tooltip } from "./ui";
import { EffortSlider } from "./ask/EffortSlider";
import { ProviderIcon } from "./ask/engineDisplay";

const FAVORITES_TAB = "__favorites__";
const isMacPlatform = () =>
  typeof navigator === "undefined" || /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent || "");

export function EffortDot({ dotColor, glowColor }: { dotColor: string; glowColor: string }) {
  return <span className="size-[7px] shrink-0 rounded-full" style={{ backgroundColor: dotColor, boxShadow: `0 0 6px ${glowColor}` }} />;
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
  splitMinHeightClass?: string;
  listPaddingClass?: string;
  railAriaLabel: string;
  searchPlaceholder: string;
  searchAriaLabel: string;
  listAriaLabel: string;
  emptySearchHint: string;
  emptyTabHint?: string;
  topBar?: ReactNode;
  renderTabHeader?: (tabId: string) => ReactNode;
  renderListFooter?: (tabId: string) => ReactNode;
  effort?: { efforts: string[]; value: string; onChange: (next: string) => void; disabled?: boolean } | null;
  footerLeft?: ReactNode;
  footerRight?: ReactNode;
  footerExtra?: ReactNode;
}

export function ModelPickerPopover<T>(p: ModelPickerPopoverProps<T>) {
  const {
    open, onOpenChange, favoritesKey, tabs, rows, preferredTabId, selectedRowKey, onPickRow, trigger,
    align = "end", side = "top", sideOffset = 8, widthClass = "w-[380px]", splitMinHeightClass = "min-h-[196px]",
    listPaddingClass = "py-1.5",
  } = p;
  const tm = useT().misc.modelPicker;
  const emptyTabHint = p.emptyTabHint ?? tm.emptyTab;

  const [activeTab, setActiveTab] = useState("");
  const [search, setSearch] = useState("");
  const [searchFocused, setSearchFocused] = useState(false);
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

  const railBarId = useId();
  const activeBar = (
    <motion.span
      layoutId={`model-rail-${railBarId}`}
      transition={SPRING_SNAPPY}
      aria-hidden="true"
      className="pointer-events-none absolute right-[3px] top-1/2 z-20 h-[20px] w-[2.5px] -translate-y-1/2 rounded-full bg-[#167b87]"
    />
  );
  const STAR_SPARK_DEGS = [0, 60, 120, 180, 240, 300];

  return (
    <Popover open={open} onOpenChange={(next) => { if (next) { setSearch(""); if (preferredTabId) setActiveTab(preferredTabId); } onOpenChange(next); }}>
      {trigger}
      <PopoverContent
        align={align} side={side} sideOffset={sideOffset}
        onOpenAutoFocus={(e) => { e.preventDefault(); searchInputRef.current?.focus(); }}
        className={`${widthClass} max-w-[calc(100vw-24px)] overflow-hidden rounded-[14px] border border-black/[0.09] bg-[#f5f5f6] p-0 text-[#18181b] shadow-[0_16px_42px_-8px_rgba(0,0,0,0.16),0_2px_8px_rgba(0,0,0,0.06)]`}
      >
        {p.topBar}
        <div className={`flex ${splitMinHeightClass}`}>
          <nav aria-label={p.railAriaLabel} className="relative flex w-[44px] shrink-0 flex-col items-center border-r border-black/[0.07] py-2">
            <Tooltip side="right" content={validFavKeys.length > 0 ? tm.favoritesCount(validFavKeys.length) : tm.favorites}>
              <button type="button" aria-label={tm.favoriteModels} aria-pressed={!isSearching && effectiveTab === FAVORITES_TAB} onClick={() => switchTab(FAVORITES_TAB)} className="relative flex size-8 items-center justify-center rounded-lg text-[#18181b] transition hover:bg-black/[0.045]">
                <Star className="h-[17px] w-[17px] fill-[#18181b] text-[#18181b]" />
                {!isSearching && effectiveTab === FAVORITES_TAB && activeBar}
              </button>
            </Tooltip>
            <div className="my-1.5 h-px w-6 bg-black/[0.08]" />
            <div className="flex flex-col items-center gap-1">
              {tabs.map((tab) => {
                const active = !isSearching && effectiveTab === tab.id;
                return (
                  <Tooltip key={tab.id} side="right" content={tab.tooltip}>
                    <button type="button" aria-label={tab.label} aria-pressed={active} onClick={() => switchTab(tab.id)} className="relative flex size-8 items-center justify-center rounded-lg transition hover:bg-black/[0.045]">
                      <ProviderIcon engine={tab.engine} provider={tab.provider} size={19} />
                      {active && activeBar}
                      {!active && tab.isCurrent && <span aria-hidden="true" className="absolute right-1 top-1 size-1.5 rounded-full bg-[#167b87]/75" />}
                    </button>
                  </Tooltip>
                );
              })}
            </div>
          </nav>

          <div className="flex min-w-0 flex-1 flex-col">
            <div className="px-3 pt-1.5">
              <div className={`relative flex h-8 items-center gap-2 border-b-[1.5px] transition-colors ${searchFocused ? "border-[#1b7f9e]" : "border-[#1b7f9e]/45"}`}>
                <Search className="h-[15px] w-[15px] shrink-0 text-zinc-400" />
                <input
                  ref={searchInputRef} type="text" value={search} onChange={(e) => setSearch(e.target.value)}
                  onFocus={() => setSearchFocused(true)} onBlur={() => setSearchFocused(false)} onKeyDown={handleSearchKeyDown}
                  placeholder={p.searchPlaceholder} aria-label={p.searchAriaLabel}
                  className="min-w-0 flex-1 bg-transparent text-sm text-[#18181b] outline-none placeholder:text-zinc-400"
                />
                {search && (
                  <button type="button" aria-label={tm.clearSearch} onClick={() => { setSearch(""); searchInputRef.current?.focus(); }} className="flex size-5 shrink-0 items-center justify-center rounded text-zinc-400 transition hover:bg-black/[0.06] hover:text-zinc-700">
                    <X className="h-3.5 w-3.5" />
                  </button>
                )}
              </div>
            </div>

            {!isSearching && effectiveTab !== FAVORITES_TAB && p.renderTabHeader?.(effectiveTab)}

            <div role="listbox" aria-label={p.listAriaLabel} className={`max-h-[268px] min-h-[156px] flex-1 overflow-y-auto px-2 ${listPaddingClass}`}>
              {visibleRows.length === 0 ? (
                <div className="flex h-[144px] flex-col items-center justify-center px-4 text-center">
                  {isSearching ? (
                    <><Search className="mb-1.5 h-5 w-5 text-zinc-300" /><p className="text-sm font-medium text-zinc-500">{tm.noMatch}</p><p className="mt-0.5 text-xs text-zinc-400">{p.emptySearchHint}</p></>
                  ) : effectiveTab === FAVORITES_TAB ? (
                    <><Star className="mb-1.5 h-5 w-5 text-zinc-300" /><p className="text-sm font-medium text-zinc-500">{tm.noFavorites}</p><p className="mt-0.5 text-xs text-zinc-400">{tm.favoritesHint}</p></>
                  ) : (
                    <p className="text-xs text-zinc-400">{emptyTabHint}</p>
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
                        className={`group/row flex h-[34px] cursor-pointer items-center gap-2 rounded-[7px] px-2 transition-colors ${highlighted ? "bg-black/[0.07]" : "hover:bg-black/[0.055]"}`}
                      >
                        <ProviderIcon engine={row.engine} provider={row.provider} size={17} />
                        <div className="flex min-w-0 flex-1 items-center gap-1.5">
                          <span className="truncate text-sm font-normal tracking-[-0.01em] text-[#18181b]" title={row.title}>{row.label}</span>
                          {selected && <Check className="h-3.5 w-3.5 shrink-0 text-zinc-600" strokeWidth={2} />}
                          {row.isDefaultBadge && <span className="shrink-0 rounded-md bg-black/[0.05] px-1.5 py-0.5 text-xs leading-4 text-zinc-500">{tm.default}</span>}
                          {showTag && <span className="shrink-0 rounded-md bg-black/[0.05] px-1.5 py-0.5 text-xs leading-4 text-zinc-500">{row.providerTag}</span>}
                        </div>
                        <div className="flex shrink-0 items-center gap-1.5">
                          <Tooltip content={favorited ? tm.unfavorite : tm.favorite} side="top">
                            <button
                              type="button" aria-label={favorited ? tm.unfavorite : tm.favorite}
                              onClick={(e) => { e.stopPropagation(); toggleFavorite(row.key); }}
                              className={`relative flex size-6 items-center justify-center rounded-md transition ${
                                favorited ? "text-[#18181b] opacity-100 hover:bg-black/[0.06]"
                                  : highlighted ? "text-zinc-500 opacity-100 hover:bg-black/[0.06] hover:text-zinc-800"
                                  : "text-zinc-400 opacity-0 hover:bg-black/[0.06] hover:text-zinc-800 group-hover/row:opacity-100 focus-visible:opacity-100"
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
                          {idx < 9 && (
                            <kbd className="inline-flex h-[20px] min-w-[26px] shrink-0 items-center justify-center rounded-[5px] bg-black/[0.055] px-1.5 font-sans text-2xs font-normal leading-none text-zinc-500 tabular-nums">
                              {shortcutPrefix}{idx + 1}
                            </kbd>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
              {!isSearching && effectiveTab !== FAVORITES_TAB && p.renderListFooter?.(effectiveTab)}
            </div>
          </div>
        </div>

        <div className="group/footer border-t border-black/[0.07]">
          {p.effort && p.effort.efforts.length > 0 && (
            <div className="px-2.5 pt-2 pb-0.5"><EffortSlider {...p.effort} /></div>
          )}
          <div className="flex items-center justify-between gap-2 px-3 pt-1.5 pb-2 text-xs text-zinc-500">
            <div className="min-w-0 truncate">{p.footerLeft}</div>
            {p.footerRight}
          </div>
          {p.footerExtra}
        </div>
      </PopoverContent>
    </Popover>
  );
}
