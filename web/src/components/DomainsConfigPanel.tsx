import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import {
  ArrowDown, ArrowUp, Check, ChevronDown, ChevronRight, Info, KeyRound, Lock,
  Pencil, PlugZap, Plus, RefreshCw, RotateCw, ShieldCheck, SlidersHorizontal, Trash2, TriangleAlert, X,
} from "lucide-react";
import {
  ApiError, apiErrorText, completeFeishuAuth, discoverSources, fetchConfig, fetchFeishuChats, fetchRules,
  getFeishuInitStatus, getSourceKeychainStatus, importGitCredential, importGithubFromGh,
  pollGithubDeviceFlow, restartDaemon, saveConfig, saveSourceKeychainToken, startFeishuAuth,
  startFeishuInit, startGithubDeviceFlow, testSourceCollector,
  type FeishuChatItem, type LarkProfileInfo, type SourceDiscovery,
} from "../api";
import type { ConfigResponseWithWechat, WechatConfig } from "../configTypes";
import { DOM_CLS, domStyle, useReloadDomains, type DomainRegistry } from "../domains";
import { tr, useT } from "../i18n";
import type {
  BucketsConfig, CollectorField, CollectorSchemaEntry, DomainConfig, DomainId, DomainUsage,
  RulesPolicy, SourcesConfig,
} from "../types";
import { cloneJson as clone, errMsg, stableStringify, useCopyFeedback } from "../utils/common";
import { isWindowsPlatform } from "../utils/shortcuts";
import {
  bucketDomainOf, classifyLocal, cloneBuckets, normalizeBuckets, normalizeBucketsDoc,
  normalizePolicy, patternError, uniqueBucketName,
} from "../utils/rules";
import type { ToastFn } from "../utils/useTodoActions";
import { CollapsibleSection, FieldError, QuickPickChips, StatusDot } from "./FormBits";
import { DomainBucketsEditor, type BucketRename } from "./wechat/DomainBucketsEditor";
import type { PrivacyFocusRequest } from "./wechat/PrivacyEditor";
import { editableWechatFields, routingChanges, wechatClientError, wechatDirty as isWechatDirty, wechatPatch } from "./wechat/routing";
import { registryOf } from "./wechat/shared";
import { WechatSourceCard, type WechatTab } from "./wechat/WechatSourceCard";
import { WechatTestTool, type RecentChatsState } from "./wechat/WechatTestTool";
import { ObsidianConfigCard } from "./notes/ObsidianConfigCard";
import { configuredMailKeychainItems, mailAdjustField, MailAccountsEditor } from "./sources/MailAccountsEditor";
import { objectListError, ObjectListEditor, visibleOptions, type Item } from "./sources/ObjectListEditor";
import { ConnectedBar, ExtLink, PendingLinkBox, StatusLine, useAuthState, type StatusMsg } from "./sources/AuthBannerBits";
import { WecomAuthBanner } from "./sources/WecomAuthBanner";
import { SourceIcon, isKnownSourceIcon } from "./SourceIcon";
import {
  Badge, Button, COLOR_SWATCHES, ColorPicker, CopyIcon, Dialog, DialogContent, DialogDescription, DialogTitle,
  Input, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Select, Skeleton, Switch, Textarea, Tooltip, useConfirm,
} from "./ui";

type LoadState = "loading" | "ok" | "missing" | "error";
type DomainEditTab = "basic" | "wechat" | `collector:${string}`;
interface Draft { domains: DomainConfig[]; sources: SourcesConfig; wechat: WechatConfig; buckets: BucketsConfig; policy: RulesPolicy; }
interface SaveError { code: string; message: string; domainId?: DomainId; field?: string; target?: "wechat"; }
interface WechatSummary { names: string[]; keywords: number; }

const CARD = "overflow-hidden rounded-xl border border-stone-200/90 bg-white";
const MASK_RE = /^•+$/;
const EMPTY_USAGE: DomainUsage = { todo_items: 0, todo_open: 0, buckets: [], feishu_streams: 0, recent_messages: 0, spellings_in_use: [] };
/** `settings.domains` messages for module-level helpers (components use `useT()`). */
const dt = () => tr().settings.domains;

const norm = (s: string) => s.trim().toLowerCase();
const streamCount = (u: DomainUsage) => (Array.isArray(u.feishu_streams) ? u.feishu_streams.length : Number(u.feishu_streams) || 0);
const spellingsOf = (d: DomainConfig) => [d.id, d.label, d.short_label, d.brief_tag, ...(d.aliases ?? [])].filter((s): s is string => typeof s === "string" && s.trim() !== "");
const compilePattern = (p: string) => { if (!p) return null; try { return new RegExp(p); } catch { return null; } };
const slugify = (s: string) => s.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^[^a-z]+/, "").replace(/-+$/g, "");
const cardEl = (id: DomainId) => document.querySelector<HTMLElement>(`[data-domain-card="${CSS.escape(id)}"]`);
const bucketsKey = (b: BucketsConfig) => JSON.stringify([b.default_bucket, Object.entries(b.buckets).map(([n, v]) => [n, stableStringify(v)])]);
const bucketsOfDomain = (b: BucketsConfig, reg: DomainRegistry, id: DomainId) =>
  Object.entries(b.buckets).filter(([, v]) => bucketDomainOf(reg, v.domain) === id).map(([n]) => n);
const draftFromConfig = (c: ConfigResponseWithWechat): Draft => ({
  domains: clone(c.domains), sources: clone(c.sources), wechat: clone(c.wechat ?? {}),
  buckets: cloneBuckets(c.buckets), policy: normalizePolicy(c.policy),
});
const defaultChangeText = (from: string, to: string) => ({
  title: dt().defaultChange.title(to),
  description: dt().defaultChange.description(from, to),
  confirmText: dt().defaultChange.confirm,
});

function deriveUniqueDomainId(label: string, domains: DomainConfig[], reserved: string[], idPattern: RegExp | null): string {
  if (!label.trim()) return "";
  const taken = (c: string) =>
    (idPattern && !idPattern.test(c)) || reserved.some((r) => norm(r) === norm(c)) ||
    domains.some((d) => norm(d.id) === norm(c) || spellingsOf(d).some((s) => norm(s) === norm(c)) || norm(d.inbox_dir.replace(/\/+$/, "").split("/").pop() ?? "") === norm(c));
  const base = slugify(label).slice(0, 28).replace(/-+$/g, "");
  if (base && !taken(base)) return base;
  const prefix = (base || "domain").slice(0, 27).replace(/-+$/g, "") || "domain";
  for (let i = 1; i < 1000; i++) if (!taken(`${prefix}-${i}`)) return `${prefix}-${i}`;
  return `d-${Date.now().toString(36).slice(-6)}`;
}

function locateField(field: string | undefined, sent: DomainConfig[] | undefined, buckets?: BucketsConfig, reg?: DomainRegistry): Pick<SaveError, "domainId" | "field" | "target"> {
  if (!field) return {};
  if (/^(wechat|policy)(\.|$)/.test(field)) return { target: "wechat", field: field.replace(/\[\d+\]$/, "") };
  if (/^buckets(\.|$)/.test(field)) {
    if (buckets && reg && field.startsWith("buckets.")) {
      const tail = field.slice(8);
      for (const n of Object.keys(buckets.buckets).sort((a, b) => b.length - a.length)) {
        if (tail === n || tail.startsWith(`${n}.`) || tail.startsWith(`${n}[`)) {
          const rest = tail === n ? "" : tail.slice(n.length + 1);
          const key = rest.replace(/\[\d+\].*$/, "").split(".")[0];
          return { domainId: bucketDomainOf(reg, buckets.buckets[n]?.domain), field: key ? `buckets.${n}.${key}` : `buckets.${n}` };
        }
      }
    }
    return { target: "wechat", field: "buckets" };
  }
  const dm = field.match(/^domains\[(\d+)\](?:\.(.+))?$/);
  if (dm) return { domainId: sent?.[Number(dm[1])]?.id, field: dm[2]?.replace(/\[\d+\]$/, "") };
  const sm = field.match(/^sources\.([^.]+)(?:\.([^.]+))?(?:\.(.+))?$/);
  return sm ? { domainId: sm[1], field: ["sources", sm[2], sm[3]].filter(Boolean).join(".") } : {};
}

function scrollParent(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) {
    const oy = getComputedStyle(p).overflowY;
    if ((oy === "auto" || oy === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

function revealInScroller(el: HTMLElement | null) {
  const scroller = el && scrollParent(el);
  if (!el || !scroller) return;
  const er = el.getBoundingClientRect(), sr = scroller.getBoundingClientRect();
  if (er.top < sr.top + 12) scroller.scrollBy({ top: er.top - sr.top - 12, behavior: "smooth" });
  else if (er.bottom > sr.bottom - 140) scroller.scrollBy({ top: Math.min(er.top - sr.top - 12, er.bottom - sr.bottom + 140), behavior: "smooth" });
}

function fieldName(field: string, schema: Record<string, CollectorSchemaEntry>): string {
  const m = dt();
  if (field === "buckets") return m.field.buckets;
  if (field.startsWith("buckets.")) {
    const key = field.split(".").pop() ?? "", label = m.wechatFieldLabels[key];
    const name = label ? field.slice(8, -(key.length + 1)) : field.slice(8);
    return label ? m.field.bucketField(name, label) : m.field.bucket(name);
  }
  if (field.startsWith("policy.")) return m.wechatFieldLabels[field.slice(7)] ?? field;
  if (field.startsWith("wechat.")) return m.field.wechatParam(field.slice(7));
  if (!field.startsWith("sources")) return m.fieldLabels[field] ?? field;
  const [, type, rawKey] = field.split(".");
  const key = rawKey?.replace(/\[\d+\]$/, "");
  const entry = type ? schema[type] : undefined;
  const label = entry?.label ?? type ?? m.field.source;
  const fl = key ? entry?.fields.find((f) => f.key === key)?.label ?? key : "";
  return fl ? `${label} · ${fl}` : label;
}

export function DomainsConfigPanel({ onToast, onChanged, onDirtyChange }: {
  onToast: ToastFn; onChanged?: () => void; onDirtyChange?: (dirty: boolean) => void;
}) {
  const reloadDomains = useReloadDomains();
  const [cfg, setCfg] = useState<ConfigResponseWithWechat | null>(null), [draft, setDraft] = useState<Draft | null>(null);
  const [loadState, setLoadState] = useState<LoadState>("loading"), [loadError, setLoadError] = useState("");
  const [saving, setSaving] = useState(false), [saveError, setSaveError] = useState<SaveError | null>(null);
  const [notices, setNotices] = useState<string[]>([]), [restarting, setRestarting] = useState(false);
  const [adding, setAdding] = useState(false), [editing, setEditing] = useState<{ id: DomainId; tab: DomainEditTab; bucket?: string } | null>(null);
  const [defaultConfirmed, setDefaultConfirmed] = useState(false), [renames, setRenames] = useState<Record<string, string>>({});
  const [recent, setRecent] = useState<RecentChatsState>({ state: "idle", chats: [] });
  const [wechatExpanded, setWechatExpanded] = useState(false);
  const [wechatTab, setWechatTab] = useState<WechatTab>("privacy");
  const [focusPattern, setFocusPattern] = useState<PrivacyFocusRequest | null>(null);
  const { confirm, dialog: confirmDialog } = useConfirm();
  const td = useT().settings.domains;
  const rootRef = useRef<HTMLDivElement>(null);

  const applyConfig = (nextCfg: ConfigResponseWithWechat) => {
    setCfg(nextCfg); setDraft(draftFromConfig(nextCfg)); setRenames({}); setDefaultConfirmed(false);
  };
  const load = useCallback(async () => {
    try {
      const res = (await fetchConfig()) as ConfigResponseWithWechat;
      if (!res.ok || !Array.isArray(res.domains)) throw new ApiError(res.error || dt().loadDomainsFailed, 0, res);
      applyConfig({
        ...res,
        versions: { domains: res.versions?.domains ?? "", sources: res.versions?.sources ?? "", buckets: res.versions?.buckets ?? "", policy: res.versions?.policy ?? "" },
        sources: res.sources ?? {}, collector_schema: res.collector_schema ?? {}, reserved_ids: res.reserved_ids ?? [],
        usage: res.usage ?? {}, wechat: res.wechat ?? {}, buckets: normalizeBucketsDoc(res.buckets), policy: normalizePolicy(res.policy),
      });
      setLoadState("ok"); setLoadError("");
      return true;
    } catch (err) {
      setLoadState((s) => (s === "ok" ? s : err instanceof ApiError && (err.status === 404 || err.status === 0) ? "missing" : "error"));
      setLoadError(errMsg(err, dt().loadFailed));
      return false;
    }
  }, []);

  useEffect(() => { void load(); }, [load]);

  const loadRecent = useCallback(async () => {
    setRecent((r) => ({ ...r, state: "loading", error: undefined }));
    try { setRecent({ state: "ok", chats: (await fetchRules()).recent_chats ?? [] }); }
    catch (err) { setRecent((r) => ({ ...r, state: "error", error: errMsg(err, dt().recentFailed) })); }
  }, []);

  const savedRegistry = useMemo(() => registryOf(cfg?.domains ?? []), [cfg?.domains]);
  const draftRegistry = useMemo(() => registryOf(draft?.domains ?? []), [draft?.domains]);
  const vaultAvailable = cfg?.capabilities?.wechat_vault !== false;
  const wechatFields = useMemo(() => editableWechatFields(cfg?.wechat_schema?.fields, vaultAvailable), [cfg?.wechat_schema, vaultAvailable]);
  const normalizedDraftBuckets = useMemo(() => (draft ? normalizeBuckets(draft.buckets, draftRegistry) : null), [draft, draftRegistry]);
  const savedNames = useMemo(() => new Set(Object.keys(cfg?.buckets?.buckets ?? {})), [cfg?.buckets]);
  const baselineIds = useMemo(() => new Set(cfg?.domains.map((d) => d.id) ?? []), [cfg]);
  const idPattern = useMemo(() => compilePattern(cfg?.id_pattern ?? ""), [cfg?.id_pattern]);

  const domainsDirty = !!(cfg && draft && stableStringify(cfg.domains) !== stableStringify(draft.domains));
  const sourcesDirty = !!(cfg && draft && stableStringify(cfg.sources) !== stableStringify(draft.sources));
  const wechatDirty = !!(cfg && draft && isWechatDirty(wechatFields, cfg.wechat ?? {}, draft.wechat));
  const bucketsDirty = !!(cfg && draft && bucketsKey(cfg.buckets) !== bucketsKey(draft.buckets));
  const policyDirty = !!(cfg && draft && stableStringify(normalizePolicy(cfg.policy)) !== stableStringify(draft.policy));
  const needsInitialSave = Boolean(cfg && cfg.domains_source !== "file");
  const anyDirty = domainsDirty || sourcesDirty || wechatDirty || bucketsDirty || policyDirty;

  useEffect(() => { onDirtyChange?.(anyDirty); }, [anyDirty, onDirtyChange]);
  useEffect(() => {
    if (!anyDirty) return;
    const h = (e: BeforeUnloadEvent) => e.preventDefault();
    window.addEventListener("beforeunload", h);
    return () => window.removeEventListener("beforeunload", h);
  }, [anyDirty]);

  useEffect(() => {
    if (!saveError) return;
    if (saveError.target === "wechat") {
      const t = window.setTimeout(() => {
        const card = document.querySelector<HTMLElement>("[data-wechat-source]");
        const invalid = card?.querySelector<HTMLElement>('[aria-invalid="true"]');
        revealInScroller(invalid ?? card); invalid?.focus({ preventScroll: true });
      }, 80);
      return () => window.clearTimeout(t);
    }
    if (!saveError.domainId) return;
    const { domainId: id, field: f } = saveError;
    setEditing({ id, tab: f?.startsWith("buckets") ? "wechat" : f?.startsWith("sources") ? (f.split(".")[1] ? `collector:${f.split(".")[1]}` : "wechat") : "basic" });
    const t = window.setTimeout(() => {
      const invalid = document.querySelector<HTMLElement>(`[data-domain-dialog="${CSS.escape(id)}"] [aria-invalid="true"]`);
      if (invalid) { invalid.scrollIntoView({ block: "center", behavior: "smooth" }); invalid.focus({ preventScroll: true }); }
      else revealInScroller(cardEl(id));
    }, 80);
    return () => window.clearTimeout(t);
  }, [saveError]);

  function edit(fn: (next: Draft) => void) {
    setDraft((prev) => {
      if (!prev) return prev;
      const next: Draft = { domains: prev.domains.map((d) => ({ ...d })), sources: { ...prev.sources }, wechat: prev.wechat, buckets: prev.buckets, policy: prev.policy };
      fn(next);
      return next;
    });
    setSaveError((e) => (e?.code === "conflict" ? e : null));
  }

  const patchDomain = (id: DomainId, patch: Partial<DomainConfig>) =>
    edit((n) => { n.domains = n.domains.map((d) => (d.id === id ? { ...d, ...patch } : d)); });
  const setCollector = (id: DomainId, type: string, value: Record<string, unknown> | undefined) => edit((n) => {
    const fd = { ...(n.sources[id] ?? {}) };
    if (value === undefined) delete fd[type]; else fd[type] = value;
    if (Object.keys(fd).length === 0 && !(cfg?.sources[id] && Object.keys(cfg.sources[id]).length === 0)) delete n.sources[id];
    else n.sources[id] = fd;
  });
  const setPolicy = (policy: RulesPolicy) => edit((n) => { n.policy = policy; });
  const move = (id: DomainId, dir: -1 | 1) => edit((n) => {
    const i = n.domains.findIndex((d) => d.id === id), j = i + dir;
    if (i >= 0 && j >= 0 && j < n.domains.length) [n.domains[i], n.domains[j]] = [n.domains[j], n.domains[i]];
  });

  function setBuckets(nextBuckets: BucketsConfig, rename?: BucketRename) {
    edit((n) => { n.buckets = nextBuckets; });
    setRenames((prev) => {
      const out: Record<string, string> = {};
      for (const [cur, orig] of Object.entries(prev)) if (nextBuckets.buckets[cur]) out[cur] = orig;
      if (rename) {
        const orig = prev[rename.from] ?? (savedNames.has(rename.from) ? rename.from : null);
        delete out[rename.from];
        if (orig && orig !== rename.to) out[rename.to] = orig;
      }
      return out;
    });
  }

  function assignChat(chat: string, domainId: DomainId) {
    if (!draft) return;
    const lc = norm(chat), nb = cloneBuckets(draft.buckets);
    for (const b of Object.values(nb.buckets)) {
      if (bucketDomainOf(draftRegistry, b.domain) !== domainId) b.chat_keywords = b.chat_keywords.filter((k) => norm(k) !== lc);
    }
    let target = bucketsOfDomain(nb, draftRegistry, domainId)[0];
    if (!target) { target = uniqueBucketName(draftRegistry.labelOf(domainId), Object.keys(nb.buckets)); nb.buckets[target] = { domain: domainId, chat_keywords: [] }; }
    if (!nb.buckets[target].chat_keywords.some((k) => norm(k) === lc)) nb.buckets[target].chat_keywords.push(chat);
    setBuckets(nb);
    const res = classifyLocal(normalizeBuckets(nb, draftRegistry), chat, draftRegistry, "", draft.policy);
    if (res.denied && !res.mentionOnly) onToast(td.assignDenied(target));
    else if (res.domain !== domainId) onToast(td.assignShadowed(target, res.bucket ?? "", res.matched ?? "", draftRegistry.labelOf(res.domain)));
    else onToast(td.assignDone(chat, draftRegistry.labelOf(domainId), target));
  }

  function toggleDeny(chat: string) {
    if (!draft) return;
    const p = draft.policy;
    if (p.deny_chats.includes(chat)) setPolicy({ ...p, deny_chats: p.deny_chats.filter((x) => x !== chat), mention_only_chats: p.mention_only_chats.filter((x) => x !== chat) });
    else { setPolicy({ ...p, deny_chats: [...p.deny_chats, chat] }); onToast(td.denyDraft(chat)); }
  }

  async function changeDefault(id: DomainId) {
    if (!draft || !cfg) return;
    const current = draft.domains.find((d) => d.is_default), target = draft.domains.find((d) => d.id === id);
    if (!target || current?.id === id) return;
    const baselineDefault = cfg.domains.find((d) => d.is_default)?.id;
    if (id !== baselineDefault) {
      const from = cfg.domains.find((d) => d.id === baselineDefault)?.label ?? current?.label ?? td.currentDefault;
      if (!(await confirm(defaultChangeText(from, target.label || id)))) return;
      setDefaultConfirmed(true);
    } else setDefaultConfirmed(false);
    edit((n) => { n.domains = n.domains.map((d) => ({ ...d, is_default: d.id === id })); });
  }

  async function removeDomain(id: DomainId) {
    if (!draft) return;
    const idx = draft.domains.findIndex((d) => d.id === id), removed = draft.domains[idx];
    if (!removed) return;
    const ownBuckets = bucketsOfDomain(draft.buckets, draftRegistry, id);
    if (baselineIds.has(id) || ownBuckets.length > 0) {
      const ok = await confirm({
        title: td.removeTitle(removed.label || id),
        description: td.removeDesc(ownBuckets),
        confirmText: td.removeConfirm, tone: "danger",
      });
      if (!ok) return;
    }
    const removedSources = draft.sources[id], removedBuckets = ownBuckets.map((n) => [n, draft.buckets.buckets[n]] as const);
    edit((n) => {
      n.domains = n.domains.filter((d) => d.id !== id); delete n.sources[id];
      if (ownBuckets.length > 0) { const nb = cloneBuckets(n.buckets); ownBuckets.forEach((k) => delete nb.buckets[k]); n.buckets = nb; }
    });
    onToast(td.removed(removed.label || id, ownBuckets.length), {
      label: td.undo,
      run: () => edit((n) => {
        if (n.domains.some((d) => d.id === id)) return;
        n.domains.splice(Math.min(idx, n.domains.length), 0, removed);
        if (removedSources) n.sources[id] = removedSources;
        if (removedBuckets.length > 0) {
          const nb = cloneBuckets(n.buckets);
          for (const [k, b] of removedBuckets) if (!nb.buckets[k]) nb.buckets[k] = clone(b);
          n.buckets = nb;
        }
      }),
    });
  }

  function clientError(d: Draft): SaveError | null {
    for (const dom of d.domains) {
      if (!dom.label.trim()) return { code: "invalid", message: td.err.labelEmpty(dom.id), domainId: dom.id, field: "label" };
      if (!/^#[0-9a-fA-F]{6}$/.test(dom.color)) return { code: "invalid", message: td.err.colorInvalid(dom.label), domainId: dom.id, field: "color" };
    }
    if (d.domains.filter((x) => x.is_default).length !== 1) return { code: "invalid", message: td.err.oneDefault };
    for (const [domainId, cols] of Object.entries(d.sources)) {
      for (const [type, val] of Object.entries(cols ?? {})) {
        for (const f of cfg?.collector_schema[type]?.fields ?? []) {
          if (f.type !== "object_list" || !Array.isArray(val?.[f.key])) continue;
          const items = val[f.key] as Item[];
          const e = objectListError(f, items, val.enabled === true, type === "mail" ? mailAdjustField : undefined);
          if (e) return { code: "invalid", message: td.collectorError(cfg?.collector_schema[type]?.label ?? type, e.message), domainId, field: `sources.${type}.${f.key}[${e.index}].${e.key}` };
          if (type === "mail") {
            for (const [idx, acct] of items.entries()) {
              const rawUrl = typeof acct.ews_url === "string" ? acct.ews_url.trim() : "";
              if (!rawUrl) continue;
              let valid = false;
              try { const u = new URL(rawUrl); valid = u.protocol === "https:" && Boolean(u.hostname) && !u.username && !u.password; } catch { valid = false; }
              if (!valid) return { code: "invalid", message: td.err.ewsUrl(String(acct.id || idx + 1)), domainId, field: `sources.mail.${f.key}[${idx}].ews_url` };
            }
          }
        }
      }
    }
    const seen = new Map<string, string>();
    for (const [name, b] of Object.entries(d.buckets.buckets)) {
      const domainId = bucketDomainOf(draftRegistry, b.domain);
      if (!name.trim()) return { code: "invalid", message: td.err.bucketEmpty, domainId, field: `buckets.${name}` };
      const lc = norm(name);
      if (seen.has(lc)) return { code: "invalid", message: td.err.bucketDuplicate(name, seen.get(lc) ?? ""), domainId, field: `buckets.${name}` };
      seen.set(lc, name);
      for (const key of ["chat_keywords", "content_keywords"] as const) {
        for (const kw of b[key] ?? []) {
          const e = patternError(kw);
          if (e) return { code: "invalid", message: td.err.bucketKeyword(name, kw, e), domainId, field: `buckets.${name}.${key}` };
        }
      }
    }
    for (const kw of d.policy.deny_chats) {
      const e = patternError(kw);
      if (e) return { code: "invalid", message: td.err.denyEntry(kw, e), target: "wechat", field: "policy.deny_chats" };
    }
    const wx = wechatClientError(wechatFields, d.wechat);
    return wx ? { code: "invalid", message: wx.message, target: "wechat", field: `wechat.${wx.key}` } : null;
  }

  async function save(confirmDefault = false, routingConfirmed = false): Promise<boolean> {
    if (!cfg || !draft || saving) return false;
    const local = clientError(draft);
    if (local) { setSaveError(local); return false; }
    if (!routingConfirmed && (bucketsDirty || policyDirty || domainsDirty)) {
      const changes = routingChanges(
        recent.state === "ok" ? recent.chats.map((c) => c.chat_name) : [],
        { buckets: cfg.buckets, policy: normalizePolicy(cfg.policy), registry: savedRegistry },
        { buckets: draft.buckets, policy: draft.policy, registry: draftRegistry },
      );
      if (changes.length > 0) {
        const shown = changes.slice(0, 12).map((c) => `· ${c.chat} → ${c.from} → ${c.to}`);
        if (changes.length > shown.length) shown.push(td.routing.more(changes.length));
        const ok = await confirm({
          title: td.routing.title(changes.length),
          description: td.routing.description(shown, recent.state === "ok"),
          confirmText: td.routing.confirm,
        });
        if (!ok) return false;
      }
    }
    const sent = draft.domains, baselineDefault = cfg.domains.find((d) => d.is_default)?.id, draftDefault = draft.domains.find((d) => d.is_default)?.id;
    const payload: Parameters<typeof saveConfig>[0] = { expected_versions: { ...cfg.versions } };
    if (domainsDirty || needsInitialSave) payload.domains = sent;
    if (sourcesDirty) payload.sources = draft.sources;
    if (wechatDirty) payload.wechat = wechatPatch(wechatFields, cfg.wechat ?? {}, draft.wechat);
    if (bucketsDirty || domainsDirty) payload.buckets = normalizeBuckets(draft.buckets, draftRegistry);
    if (policyDirty) payload.policy = draft.policy;
    if (baselineDefault !== draftDefault && (confirmDefault || defaultConfirmed)) payload.confirm_default_change = true;
    const broken = (payload.buckets && cfg.buckets_error ? td.brokenBuckets(cfg.buckets_error) : "") || (payload.policy && cfg.policy_error ? td.brokenPolicy(cfg.policy_error) : "");
    if (broken) { setSaveError({ code: "invalid", target: "wechat", message: td.brokenHint(broken) }); return false; }

    setSaving(true); setSaveError(null);
    try {
      const res = await saveConfig(payload);
      if (res.ok) {
        setNotices(res.notices ?? []);
        if (!(await load())) {
          applyConfig({
            ...cfg, versions: { ...cfg.versions, ...res.versions }, domains: res.domains, sources: res.sources,
            buckets: res.buckets ? normalizeBucketsDoc(res.buckets) : normalizeBuckets(draft.buckets, draftRegistry),
            policy: normalizePolicy(res.policy ?? draft.policy), wechat: draft.wechat,
          });
        }
        if (recent.state === "ok") void loadRecent();
        void reloadDomains(); onChanged?.(); onToast(td.saved);
        (rootRef.current && scrollParent(rootRef.current))?.scrollTo({ top: 0, behavior: "smooth" });
        return true;
      }
      if (res.code === "confirm_required") {
        const from = cfg.domains.find((d) => d.id === baselineDefault)?.label ?? td.currentDefault;
        const to = draft.domains.find((d) => d.id === draftDefault)?.label ?? draftDefault ?? td.newDefault;
        if (await confirm(defaultChangeText(from, to))) { setDefaultConfirmed(true); setSaving(false); return await save(true, true); }
        return false;
      }
      if (res.code === "conflict") { setSaveError({ code: "conflict", message: apiErrorText(res, td.conflict) }); return false; }
      setSaveError({ code: res.code, message: apiErrorText(res, td.saveFailed), ...locateField(res.field, sent, draft.buckets, draftRegistry) });
      return false;
    } catch (err) {
      const msg = errMsg(err, td.saveError);
      setSaveError({ code: "error", message: msg }); onToast(msg);
      return false;
    } finally { setSaving(false); }
  }

  async function restartFeishu() {
    setRestarting(true);
    try {
      const res = await restartDaemon("feishu-events");
      onToast(res.ok ? td.restarted(res.label || "feishu-events") : res.error || td.restartFailed);
      if (res.ok) { setNotices((l) => l.filter((n) => !n.includes("feishu-events"))); onChanged?.(); }
    } catch (err) { onToast(errMsg(err, td.restartError)); }
    finally { setRestarting(false); }
  }

  if (loadState === "loading" && !cfg) return <div className={`${CARD} space-y-3 p-6`}><Skeleton className="h-5 w-48" /><Skeleton className="h-40 w-full rounded-xl" /><Skeleton className="h-40 w-full rounded-xl" /></div>;
  if (!cfg || !draft || !normalizedDraftBuckets) {
    return (
      <div className={`${CARD} p-8 text-center text-xs text-stone-500`}>
        <div className="text-sm font-medium text-stone-700">{loadState === "missing" ? td.apiMissing : td.loadFailedTitle}</div>
        <div className="mt-1 text-xs text-stone-400">{loadError}</div>
        <Button variant="secondary" size="sm" onClick={() => void load()} className="mt-3"><RefreshCw className="h-3.5 w-3.5" />{td.retry}</Button>
      </div>
    );
  }

  const wechatFor = (id: DomainId): WechatSummary => {
    const names = bucketsOfDomain(draft.buckets, draftRegistry, id);
    return { names, keywords: names.reduce((n, b) => n + draft.buckets.buckets[b].chat_keywords.length + (draft.buckets.buckets[b].content_keywords?.length ?? 0), 0) };
  };
  const isDomainDirty = (d: DomainConfig) => {
    const base = cfg.domains.find((b) => b.id === d.id);
    if (!base || stableStringify(base) !== stableStringify(d) || stableStringify(cfg.sources[d.id] ?? null) !== stableStringify(draft.sources[d.id] ?? null)) return true;
    return JSON.stringify(bucketsOfDomain(cfg.buckets, savedRegistry, d.id).map((n) => [n, stableStringify(cfg.buckets.buckets[n])])) !== JSON.stringify(bucketsOfDomain(draft.buckets, draftRegistry, d.id).map((n) => [n, stableStringify(draft.buckets.buckets[n])]));
  };
  const reloadFromServer = async () => { setSaveError(null); onToast((await load()) ? td.reloaded : td.reloadFailed); };
  const handleReload = async () => {
    if (anyDirty && !(await confirm({ title: td.reloadTitle, description: td.reloadDesc, confirmText: td.reloadConfirm, tone: "danger" }))) return;
    await reloadFromServer();
  };
  const discard = () => { setDraft(draftFromConfig(cfg)); setRenames({}); setDefaultConfirmed(false); setSaveError(null); setAdding(false); setEditing(null); };
  const editingDomain = editing ? draft.domains.find((d) => d.id === editing.id) ?? null : null;
  const domainShortcuts = draft.domains.map((d) => ({
    id: d.id,
    label: d.short_label || d.label,
    color: d.color,
    bucketCount: bucketsOfDomain(draft.buckets, draftRegistry, d.id).length,
  }));
  const scrollToWechat = (tab?: WechatTab) => {
    setWechatExpanded(true);
    if (tab) setWechatTab(tab);
    window.requestAnimationFrame(() => revealInScroller(document.querySelector<HTMLElement>("[data-wechat-source]")));
  };
  const locateDenyPattern = (pattern: string) => {
    setWechatExpanded(true);
    setWechatTab("privacy");
    setFocusPattern((prev) => ({ pattern, seq: (prev?.seq ?? 0) + 1 }));
    window.requestAnimationFrame(() => revealInScroller(document.querySelector<HTMLElement>("[data-wechat-source]")));
  };
  const openDomainBucket = (domainId: DomainId, bucket?: string | null) => {
    setEditing({ id: domainId, tab: "wechat", bucket: bucket ?? undefined });
  };
  const isDomainBucketsDirty = (d: DomainConfig) =>
    JSON.stringify(bucketsOfDomain(cfg.buckets, savedRegistry, d.id).map((n) => [n, stableStringify(cfg.buckets.buckets[n])])) !==
    JSON.stringify(bucketsOfDomain(draft.buckets, draftRegistry, d.id).map((n) => [n, stableStringify(draft.buckets.buckets[n])]));
  const dirtyTargets: Array<{ label: string; onClick: () => void }> = [
    ...(domainsDirty ? [{ label: td.dirty.domains, onClick: () => { const d = draft.domains.find((x) => { const b = cfg.domains.find((y) => y.id === x.id); return !b || stableStringify(b) !== stableStringify(x); }); if (d) revealInScroller(cardEl(d.id)); } }] : []),
    ...(sourcesDirty ? [{ label: td.dirty.sources, onClick: () => { const d = draft.domains.find((x) => stableStringify(cfg.sources[x.id] ?? null) !== stableStringify(draft.sources[x.id] ?? null)); if (d) revealInScroller(cardEl(d.id)); } }] : []),
    ...(wechatDirty ? [{ label: td.dirty.wechat, onClick: () => scrollToWechat("advanced") }] : []),
    ...(bucketsDirty ? [{ label: td.dirty.buckets, onClick: () => { const d = draft.domains.find(isDomainBucketsDirty); if (d) openDomainBucket(d.id); else scrollToWechat("routing"); } }] : []),
    ...(policyDirty ? [{ label: td.dirty.policy, onClick: () => scrollToWechat("privacy") }] : []),
  ];

  return (
    <div ref={rootRef} className="space-y-4">
      {confirmDialog}
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-500">
        <span>{td.total(draft.domains.length)}</span>
        <Button variant="secondary" size="sm" onClick={() => void handleReload()}><RefreshCw className="h-3.5 w-3.5" />{td.reload}</Button>
      </div>
      {(cfg.domains_source !== "file" || cfg.sources_source !== "file") && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl bg-amber-50 px-3 py-2 text-xs text-amber-800 ring-1 ring-amber-200">
          <div className="flex min-w-0 flex-1 items-start gap-2">
            <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{td.usingExample}</span>
          </div>
          {needsInitialSave && !anyDirty && (
            <Button variant="primary" size="xs" disabled={saving} loading={saving} onClick={() => void save()}>
              {saving ? td.saving : td.save}
            </Button>
          )}
        </div>
      )}
      {notices.length > 0 && (
        <div className="rounded-xl bg-emerald-50 px-3 py-2.5 text-xs text-emerald-800 ring-1 ring-emerald-200" role="status">
          <div className="flex items-start gap-2">
            <ul className="min-w-0 flex-1 list-disc space-y-0.5 pl-4">{notices.map((n, i) => <li key={i}>{n}</li>)}</ul>
            <Tooltip content={td.closeNotice}><Button variant="ghost" size="icon-xs" onClick={() => setNotices([])} aria-label={td.closeNoticeAria}><X className="h-3.5 w-3.5" /></Button></Tooltip>
          </div>
          {notices.some((n) => n.includes("feishu-events")) && <Button variant="secondary" size="sm" className="mt-2" loading={restarting} onClick={() => void restartFeishu()}>{!restarting && <RotateCw className="h-3.5 w-3.5" />}{td.restartFeishu}</Button>}
        </div>
      )}
      <WechatSourceCard
        schema={cfg.wechat_schema ?? null} vaultAvailable={vaultAvailable} draft={draft.wechat} onChange={(wechat) => edit((n) => { n.wechat = wechat; })} policy={draft.policy} onPolicyChange={setPolicy}
        recentChats={recent.chats} domainShortcuts={domainShortcuts} onOpenDomainWechat={(id) => openDomainBucket(id)}
        expanded={wechatExpanded} onExpandedChange={(open) => { setWechatExpanded(open); if (!open) setFocusPattern(null); }}
        tab={wechatTab} onTabChange={(t) => { setWechatTab(t); if (t !== "privacy") setFocusPattern(null); }} focusPattern={focusPattern} policyDirty={policyDirty} wechatDirty={wechatDirty}
        error={saveError?.target === "wechat" ? saveError : null} usingExample={cfg.sources_source !== "file"} confirm={confirm}
        testTool={(
          <WechatTestTool
            registry={draftRegistry} buckets={normalizedDraftBuckets} policy={draft.policy} draftDirty={anyDirty}
            recent={recent} onLoadRecent={() => void loadRecent()} onAssign={assignChat} onToggleDeny={toggleDeny}
            onLocateDeny={locateDenyPattern} onOpenBucket={openDomainBucket} confirm={confirm}
          />
        )}
      />
      {cfg.domains_source === "file" && <ObsidianConfigCard onToast={onToast} />}
      <div className="space-y-3">
        {draft.domains.map((d, idx) => (
          <DomainCard key={d.id} domain={d} index={idx} total={draft.domains.length} isNew={!baselineIds.has(d.id)} isDirty={isDomainDirty(d)} usage={cfg.usage[d.id] ?? EMPTY_USAGE}
            sources={draft.sources[d.id]} schema={cfg.collector_schema} wechat={wechatFor(d.id)} hasError={saveError?.domainId === d.id}
            onPatch={(patch) => patchDomain(d.id, patch)} onEdit={(tab) => setEditing({ id: d.id, tab })} onMove={(dir) => move(d.id, dir)} onDelete={() => void removeDomain(d.id)} />
        ))}
      </div>
      {editing && editingDomain && (
        <DomainEditDialog
          domain={editingDomain} tab={editing.tab} onTabChange={(tab) => setEditing((prev) => (prev ? { ...prev, tab } : prev))} isNew={!baselineIds.has(editingDomain.id)}
          isDirty={isDomainDirty(editingDomain)} anyDirty={anyDirty} saving={saving} baseline={cfg.domains.find((b) => b.id === editingDomain.id)}
          others={draft.domains.filter((o) => o.id !== editingDomain.id)} usage={cfg.usage[editingDomain.id] ?? EMPTY_USAGE} sources={draft.sources[editingDomain.id]} savedSources={cfg.sources[editingDomain.id]}
          schema={cfg.collector_schema} wechatCount={wechatFor(editingDomain.id).names.length} error={saveError && (!saveError.domainId || saveError.domainId === editingDomain.id) ? saveError : null}
          wechatEditor={<DomainBucketsEditor domainId={editingDomain.id} registry={draftRegistry} buckets={draft.buckets} derivedDefault={normalizedDraftBuckets.default_bucket} defaultDomainLabel={draftRegistry.labelOf(draftRegistry.defaultId)} savedNames={savedNames} renames={renames} highlightBucket={editing.bucket} error={saveError?.domainId === editingDomain.id && saveError.field?.startsWith("buckets") ? saveError : null} confirm={confirm} onChange={setBuckets} />}
          onPatch={(patch) => patchDomain(editingDomain.id, patch)} onCollector={(t, v) => setCollector(editingDomain.id, t, v)}
          onMakeDefault={() => void changeDefault(editingDomain.id)} onSave={async () => { if (await save()) setEditing(null); }} onClose={() => setEditing(null)}
        />
      )}
      <button type="button" onClick={() => setAdding(true)} className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-dashed border-stone-300/90 py-2.5 text-sm font-medium text-stone-500 transition hover:border-stone-400 hover:bg-stone-50 hover:text-stone-900"><Plus className="h-4 w-4" />{td.addDomain}</button>
      {adding && (
        <AddDomainDialog domains={draft.domains} reserved={cfg.reserved_ids} idPattern={idPattern} idPatternText={cfg.id_pattern} usedColors={draft.domains.map((d) => d.color.toLowerCase())} onCancel={() => setAdding(false)}
          onAdd={(d) => { edit((n) => { n.domains = [...n.domains, d]; }); setAdding(false); setEditing({ id: d.id, tab: "basic" }); window.setTimeout(() => revealInScroller(cardEl(d.id)), 50); }} />
      )}
      {(anyDirty || saveError) && (
        <div className="sticky -bottom-4 z-10 -mx-4 -mb-4 border-t border-stone-200/90 bg-white/95 px-4 py-2.5 backdrop-blur sm:-bottom-5 sm:-mx-5 sm:-mb-5 sm:px-5">
          {saveError && (
            <ErrorAlert className="mb-2 py-2" right={saveError.code === "conflict" && <Button variant="secondary" size="xs" onClick={() => void reloadFromServer()}><RefreshCw className="h-3 w-3" />{td.reload}</Button>}>
              {saveError.code === "in_use" && <span className="font-semibold">{td.inUse}</span>}{saveError.message}
              {saveError.domainId && <span className="ml-1 text-rose-500">{td.errorWhere(draft.domains.find((x) => x.id === saveError.domainId)?.label ?? saveError.domainId, saveError.field ? fieldName(saveError.field, cfg.collector_schema) : "")}</span>}
              {saveError.target === "wechat" && <span className="ml-1 text-rose-500">{td.sharedWechat(saveError.field ? fieldName(saveError.field, cfg.collector_schema) : "")}</span>}
            </ErrorAlert>
          )}
          {anyDirty && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="inline-flex flex-wrap items-center gap-1.5 text-xs font-medium text-amber-700">
                <StatusDot warn />
                <span>{td.unsaved}</span>
                {dirtyTargets.map((item, idx) => (
                  <span key={item.label} className="inline-flex items-center gap-1.5">
                    {idx > 0 && <span className="text-amber-400">·</span>}
                    <button type="button" onClick={item.onClick} className="cursor-pointer underline decoration-amber-400/70 underline-offset-2 transition hover:text-amber-900 hover:decoration-amber-700">
                      {item.label}
                    </button>
                  </span>
                ))}
              </span>
              <div className="flex items-center gap-1.5">
                <Button variant="secondary" size="sm" disabled={saving} onClick={discard}>{td.discard}</Button>
                <Button variant="primary" size="sm" disabled={saving} loading={saving} onClick={() => void save()}>{saving ? td.saving : td.save}</Button>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Shared micro-components

const ErrorAlert = ({ children, right, className = "" }: { children: ReactNode; right?: ReactNode; className?: string }) => (
  <div role="alert" className={`flex flex-wrap items-center gap-2 rounded-lg bg-rose-50 px-3 py-1.5 text-xs text-rose-700 ring-1 ring-rose-200 ${className}`}>
    <TriangleAlert className="h-3.5 w-3.5 shrink-0" /><span className="min-w-0 flex-1">{children}</span>{right}
  </div>
);
function LabelRow({ htmlFor, label, required, tooltip }: { htmlFor?: string; label: string; required?: boolean; tooltip?: string }) {
  return (
    <div className="mb-1 flex items-center gap-1 text-xs font-medium text-stone-600">
      <label htmlFor={htmlFor}>{label}{required && <span className="ml-0.5 text-rose-500" aria-hidden>*</span>}</label>
      {tooltip && <Tooltip content={tooltip}><span tabIndex={0} role="note" aria-label={tooltip} className="inline-flex rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-stone-900/15"><Info className="h-3 w-3 text-stone-400" aria-hidden /></span></Tooltip>}
    </div>
  );
}

function TextField({ label, value, onChange, error, errorText, placeholder, readOnly, tooltip, required, mono, autoFocus }: {
  label: string; value: string; onChange?: (v: string) => void; error?: boolean; errorText?: string | null;
  placeholder?: string; readOnly?: boolean; tooltip?: string; required?: boolean; mono?: boolean; autoFocus?: boolean;
}) {
  const id = useId();
  return (
    <div className="min-w-0">
      <LabelRow htmlFor={id} label={label} required={required} tooltip={tooltip} />
      <Input id={id} size="sm" autoFocus={autoFocus} value={value} readOnly={readOnly} error={error} placeholder={placeholder} onChange={(e) => onChange?.(e.target.value)} aria-invalid={error || undefined} className={`${mono ? "font-mono" : ""} ${readOnly ? "bg-stone-50 text-stone-500 focus:ring-0" : ""}`} />
      <FieldError message={errorText} className="mt-1" />
    </div>
  );
}

// ---------------------------------------------------------------------------
// Domain card & edit modal

function DomainCard({ domain: d, index, total, isNew, isDirty, usage, sources, schema, wechat, hasError, onPatch, onEdit, onMove, onDelete }: {
  domain: DomainConfig; index: number; total: number; isNew: boolean; isDirty: boolean; usage: DomainUsage;
  sources: Record<string, Record<string, unknown>> | undefined; schema: Record<string, CollectorSchemaEntry>;
  wechat: WechatSummary; hasError: boolean; onPatch: (patch: Partial<DomainConfig>) => void;
  onEdit: (tab: DomainEditTab) => void; onMove: (dir: -1 | 1) => void; onDelete: () => void;
}) {
  const tc = useT().settings.domains.card;
  const configured = Object.keys(sources ?? {}), wxCount = wechat.names.length, streams = streamCount(usage);
  const blockers = [
    !isNew && usage.todo_items > 0 && tc.todoItems(usage.todo_items),
    !isNew && streams > 0 && tc.streams(streams),
    !isNew && usage.recent_messages > 0 && tc.recentMessages(usage.recent_messages),
    configured.length > 0 && tc.hasSources,
    d.is_default && tc.isDefault,
    total <= 1 && tc.lastOne,
  ].filter(Boolean) as string[];
  const deleteTip = blockers.length ? tc.cantDelete(blockers)
    : isNew ? tc.deleteNew : wxCount > 0 ? tc.deleteWithBuckets(wxCount) : tc.deleteUnused;

  return (
    <div
      data-domain-card={d.id} style={domStyle(d.color)}
      onClick={(e) => { if (!(e.target as HTMLElement).closest("button, input, a, [role='button']")) onEdit("basic"); }}
      className={`group flex cursor-pointer items-start justify-between gap-3 rounded-xl border bg-white px-4 py-3 transition-colors ${hasError ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90 hover:border-stone-300 hover:bg-stone-50/40"}`}
    >
      <div className="flex min-w-0 flex-1 items-start gap-3">
        <div className="pt-0.5"><ColorPicker value={d.color} onChange={(color) => onPatch({ color })} ariaLabel={tc.colorAria(d.label || d.id)} /></div>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-sm font-semibold text-stone-900">{d.label || d.id}</span>
            <Tooltip content={isNew ? tc.idNewTip : dt().idTooltip}>
              <span className="rounded-md bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-500">{d.id}</span>
            </Tooltip>
            {isNew && <Badge tone="indigo">{tc.isNew}</Badge>}
            {!isNew && isDirty && <Badge tone="warn">{tc.unsaved}</Badge>}
            {d.is_default && <Badge tone="dark">{tc.defaultDomain}</Badge>}
            {d.isolation === "strict" && <Badge tone="neutral"><Lock className="h-3 w-3" />{tc.strict}</Badge>}
            {d.work && <Badge tone="neutral">{tc.work}</Badge>}
          </div>
          {d.description && <p className="truncate text-xs leading-relaxed text-stone-500">{d.description}</p>}
          <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
            {configured.map((t) => {
              const info = collectorChipInfo(t, schema[t], sources?.[t]);
              return (
                <button key={t} type="button" onClick={() => onEdit(`collector:${t}`)} className="inline-flex items-center gap-1 rounded-md border border-stone-200/80 bg-stone-50/80 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600 transition hover:border-stone-300 hover:bg-stone-100 hover:text-stone-900">
                  <StatusDot ok={info.ok} warn={info.warn} />
                  {isKnownSourceIcon(t) && <SourceIcon source={t} size={13} />}
                  <span className="max-w-[14rem] truncate">{info.label}</span>
                  {info.meta && <span className="text-stone-400">{info.meta}</span>}
                </button>
              );
            })}
            {wxCount > 0 && (
              <button type="button" onClick={() => onEdit("wechat")} className="inline-flex items-center gap-1 rounded-md border border-stone-200/80 bg-stone-50/80 px-2 py-0.5 text-xs font-medium leading-4 text-stone-600 transition hover:border-stone-300 hover:bg-stone-100 hover:text-stone-900">
                <SourceIcon source="wechat" size={13} /><span className="max-w-[16rem] truncate">{tc.wechatChip(wechat.names)}</span><span className="text-stone-400">{tc.keywords(wechat.keywords)}</span>
              </button>
            )}
            {configured.length === 0 && wxCount === 0 && <button type="button" onClick={() => onEdit("wechat")} className="text-xs text-stone-400 transition hover:text-stone-700">{tc.noSources}</button>}
          </div>
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-0.5">
        <Tooltip content={tc.moveUp}><Button variant="ghost" size="icon-xs" disabled={index === 0} onClick={() => onMove(-1)} aria-label={tc.moveUpAria(d.label)}><ArrowUp className="h-3.5 w-3.5" /></Button></Tooltip>
        <Tooltip content={tc.moveDown}><Button variant="ghost" size="icon-xs" disabled={index === total - 1} onClick={() => onMove(1)} aria-label={tc.moveDownAria(d.label)}><ArrowDown className="h-3.5 w-3.5" /></Button></Tooltip>
        <Tooltip content={deleteTip}><span tabIndex={blockers.length ? 0 : -1} className="inline-flex"><Button variant="danger-ghost" size="icon-xs" disabled={blockers.length > 0} onClick={onDelete} aria-label={tc.deleteAria(d.label)}><Trash2 className="h-3.5 w-3.5" /></Button></span></Tooltip>
        <span className="mx-1 h-4 w-px bg-stone-200/90" aria-hidden="true" />
        <Button variant="secondary" size="xs" onClick={() => onEdit("basic")}><Pencil className="h-3 w-3" />{tc.configure}</Button>
      </div>
    </div>
  );
}

function DomainEditDialog({
  domain: d, tab, onTabChange, isNew, isDirty, anyDirty, saving, baseline, others, usage, sources, savedSources, schema,
  wechatCount, wechatEditor, error, onPatch, onCollector, onMakeDefault, onSave, onClose,
}: {
  domain: DomainConfig; tab: DomainEditTab; onTabChange: (tab: DomainEditTab) => void;
  isNew: boolean; isDirty: boolean; anyDirty: boolean; saving: boolean; baseline?: DomainConfig;
  others: DomainConfig[]; usage: DomainUsage; sources: Record<string, Record<string, unknown>> | undefined;
  savedSources?: Record<string, Record<string, unknown>>;
  schema: Record<string, CollectorSchemaEntry>; wechatCount: number; wechatEditor: ReactNode;
  error: SaveError | null; onPatch: (patch: Partial<DomainConfig>) => void;
  onCollector: (type: string, value: Record<string, unknown> | undefined) => void;
  onMakeDefault: () => void; onSave: () => Promise<void>; onClose: () => void;
}) {
  const td = useT().settings.domains, tg = td.dialog;
  const descId = useId(), labelId = useId();
  const [addSourceOpen, setAddSourceOpen] = useState(false);
  const [discovery, setDiscovery] = useState<SourceDiscovery | null>(null);
  const preSaveRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerPreSave = useCallback((fn: (() => Promise<boolean>) | null) => { preSaveRef.current = fn; }, []);
  const handleDialogSave = async () => {
    if (preSaveRef.current && !(await preSaveRef.current())) return;
    await onSave();
  };
  const refreshDiscovery = useCallback(async () => {
    const svcs = Object.values(sources ?? {}).map((c) => (typeof c?.keychain_service === "string" ? c.keychain_service.trim() : "")).filter(Boolean);
    try { const res = await discoverSources(svcs); if (res?.ok) setDiscovery(res); } catch { /* ignore */ }
  }, [sources]);
  useEffect(() => { void refreshDiscovery(); }, [d.id]);

  const errField = error?.field;
  const errOn = (f: string) => !!error && errField === f;
  const errText = (f: string) => (errOn(f) ? error?.message : null);
  const showCustomTags = d.short_label !== d.label || d.brief_tag !== d.label || errOn("short_label") || errOn("brief_tag");
  const collectorTypes = Object.keys(schema);
  const allConfiguredTypes = [...collectorTypes.filter((t) => Boolean(sources?.[t])), ...Object.keys(sources ?? {}).filter((t) => !schema[t])];
  const unconfiguredTypes = collectorTypes.filter((t) => !sources?.[t]);
  const activeTab: DomainEditTab = tab === "basic" || tab === "wechat" ? tab : tab.startsWith("collector:") && sources?.[tab.slice(10)] ? tab : allConfiguredTypes[0] ? `collector:${allConfiguredTypes[0]}` : "wechat";
  const activeCollectorType = activeTab.startsWith("collector:") ? activeTab.slice(10) : null;

  useEffect(() => {
    if (!error?.field) return;
    if (error.field.startsWith("buckets")) onTabChange("wechat");
    else if (error.field.startsWith("sources.")) { const t = error.field.split(".")[1]; if (t && sources?.[t]) onTabChange(`collector:${t}`); }
    else onTabChange("basic");
  }, [error]);

  const inUse = new Set(usage.spellings_in_use.map(norm));
  const otherSpellings = new Map<string, string>();
  for (const o of others) for (const s of spellingsOf(o)) if (!otherSpellings.has(norm(s))) otherSpellings.set(norm(s), o.label || o.id);
  const orphaned = baseline
    ? (["label", "short_label", "brief_tag"] as const).map((k) => baseline[k]).filter((old, i, arr) => old && arr.indexOf(old) === i && inUse.has(norm(old)) && !spellingsOf(d).some((s) => norm(s) === norm(old)))
    : [];

  const tabs: Array<{ id: DomainEditTab; label: string; icon: ReactNode; badge?: ReactNode; hasErr: boolean; sep?: boolean }> = [
    { id: "basic", label: tg.tabBasic, icon: <SlidersHorizontal className="h-4 w-4" />, hasErr: Boolean(error && (!errField || !(errField.startsWith("sources") || errField.startsWith("buckets")))), sep: true },
    ...allConfiguredTypes.map((type) => {
      const val = sources?.[type];
      const mailAccounts = type === "mail" && Array.isArray(val?.accounts) ? (val.accounts as Item[]) : null;
      const mailActive = mailAccounts ? mailAccounts.filter((a) => a.enabled !== false).length : 0;
      const dotCls = val?.enabled === false
        ? "bg-stone-300"
        : mailAccounts && mailActive === 0
          ? "bg-amber-400"
          : "bg-emerald-500";
      return {
        id: `collector:${type}` as DomainEditTab,
        label: schema[type]?.label || type,
        icon: (
          <span className="inline-flex items-center gap-1.5">
            <span className={`h-1.5 w-1.5 rounded-full ${dotCls}`} />
            {isKnownSourceIcon(type) && <SourceIcon source={type} size={14} />}
          </span>
        ),
        badge: mailAccounts && mailAccounts.length > 0 ? <span className="rounded bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-500">{mailAccounts.length}</span> : undefined,
        hasErr: Boolean(errField?.startsWith(`sources.${type}`)),
      };
    }),
    { id: "wechat", label: tg.tabWechat, icon: <SourceIcon source="wechat" size={14} />, badge: wechatCount > 0 ? <span className="rounded bg-stone-100 px-1.5 py-0.5 font-mono text-xs leading-4 text-stone-500">{wechatCount}</span> : undefined, hasErr: Boolean(errField?.startsWith("buckets")) },
  ];

  const toggleCards = [
    { key: "isolation", title: tg.isolation, desc: d.isolation === "strict" ? tg.isolationStrictDesc : tg.isolationNormalDesc, control: <SegmentedControl value={d.isolation} onChange={(v) => onPatch({ isolation: v })} options={[{ value: "strict", label: tg.strict }, { value: "normal", label: tg.normal }]} /> },
    { key: "work", title: tg.work, desc: d.work ? tg.workOnDesc : tg.workOffDesc, control: <Switch checked={d.work} onCheckedChange={(v) => onPatch({ work: v })} label={d.work ? tg.on : tg.off} /> },
    { key: "calendar", title: tg.calendar, desc: d.calendar ? tg.calendarOnDesc : tg.calendarOffDesc, control: <Switch checked={Boolean(d.calendar)} onCheckedChange={(v) => onPatch({ calendar: v })} label={d.calendar ? tg.on : tg.off} /> },
  ];

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex min-h-[min(480px,78vh)] max-h-[min(84vh,720px)] w-[calc(100vw-2rem)] max-w-3xl flex-col" aria-label={tg.aria(d.label || d.id)}>
        <div data-domain-dialog={d.id} style={domStyle(d.color)} className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              <ColorPicker value={d.color} onChange={(color) => onPatch({ color })} ariaLabel={td.card.colorAria(d.label || d.id)} invalid={errOn("color")} />
              <DialogTitle className="truncate text-base font-semibold text-stone-900">{d.label || d.id}</DialogTitle>
              <DialogDescription className="sr-only">{tg.description}</DialogDescription>
              {isNew && <Badge tone="indigo">{tg.isNew}</Badge>}
              {d.is_default && <Badge tone="dark">{tg.defaultDomain}</Badge>}
            </div>
            <div className="flex shrink-0 items-center gap-1">
              {!d.is_default && <Button variant="ghost" size="xs" onClick={onMakeDefault} className="text-stone-500 hover:text-stone-900">{tg.makeDefault}</Button>}
              <Tooltip content={tg.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tg.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
            </div>
          </div>

          <div role="tablist" aria-label={tg.tabsAria} className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-stone-100 bg-stone-50/70 px-5 py-2.5">
            {tabs.map((t) => (
              <div key={t.id} className="contents">
                <button type="button" role="tab" aria-selected={activeTab === t.id} onClick={() => onTabChange(t.id)}
                  className={`inline-flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-sm transition ${activeTab === t.id ? "bg-white font-semibold text-stone-900 shadow-2xs ring-1 ring-stone-200/80" : "font-medium text-stone-600 hover:bg-stone-200/50 hover:text-stone-900"}`}>
                  {t.icon}{t.label}{t.badge}{t.hasErr && <StatusDot error />}
                </button>
                {t.sep && <span className="mx-0.5 h-4 w-px shrink-0 bg-stone-200/90" aria-hidden="true" />}
              </div>
            ))}
            {unconfiguredTypes.length > 0 && (
              <Popover open={addSourceOpen} onOpenChange={setAddSourceOpen}>
                <PopoverTrigger asChild>
                  <button type="button" className="ml-auto inline-flex items-center gap-1 rounded-lg border border-dashed border-stone-300/90 bg-white/80 px-2.5 py-1.5 text-xs font-medium text-stone-600 transition hover:border-stone-400 hover:bg-white hover:text-stone-900">
                    <Plus className="h-3.5 w-3.5" />{tg.addSource}
                  </button>
                </PopoverTrigger>
                <PopoverContent align="end" className="w-52 p-1.5">
                  <div className="px-2.5 py-1 text-xs font-medium text-stone-400">{tg.pickCollector}</div>
                  <div className="space-y-0.5">
                    {unconfiguredTypes.map((type) => (
                      <button key={type} type="button" onClick={() => {
                        const cliMissing = (type === "feishu" && discovery != null && !discovery.lark_cli.installed)
                          || (type === "wecom" && discovery != null && !discovery.wecom_cli?.installed);
                        onCollector(type, newCollectorValue(schema[type], !cliMissing));
                        onTabChange(`collector:${type}`);
                        setAddSourceOpen(false);
                      }}
                        className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-sm font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950">
                        <span className="flex items-center gap-1.5">
                          {isKnownSourceIcon(type) ? <SourceIcon source={type} size={14} /> : <Plus className="h-3.5 w-3.5 text-stone-400" />}
                          {schema[type]?.label || type}
                        </span>
                        {type === "mail" && <span className="text-2xs font-normal text-stone-400">IMAP / EWS</span>}
                        {type === "dingtalk" && <Badge tone="warn">Beta</Badge>}
                      </button>
                    ))}
                  </div>
                </PopoverContent>
              </Popover>
            )}
          </div>

          <div className={`min-h-0 flex-1 overflow-y-auto ${activeTab === "basic" ? "bg-white" : "bg-stone-50/45"}`}>
            {activeTab === "basic" ? (
              <div className="space-y-4 px-5 py-4">
                {errOn("color") && <FieldError message={error?.message} className="mt-1" />}
                <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
                  <div className="min-w-0 md:col-span-4">
                    <LabelRow htmlFor={labelId} label={tg.name} required />
                    <Input id={labelId} size="sm" value={d.label} error={errOn("label")} placeholder={tg.namePlaceholder} aria-invalid={errOn("label") || undefined}
                      onChange={(e) => onPatch(showCustomTags ? { label: e.target.value } : { label: e.target.value, short_label: e.target.value, brief_tag: e.target.value })} />
                    <FieldError message={errText("label")} className="mt-1" />
                  </div>
                  {isNew && (
                    <div className="min-w-0 md:col-span-3">
                      <TextField label={tg.inbox} value={d.inbox_dir} onChange={(v) => onPatch({ inbox_dir: v })} mono tooltip={tg.inboxTip} error={errOn("inbox_dir")} errorText={errText("inbox_dir")} />
                    </div>
                  )}
                  <div className={`min-w-0 ${isNew ? "md:col-span-5" : "md:col-span-8"}`}>
                    <LabelRow label={tg.aliases} tooltip={tg.aliasesTip} />
                    <AliasInput aliases={d.aliases ?? []} inUse={inUse} ownSpellings={[d.id, d.label, d.short_label, d.brief_tag]} otherSpellings={otherSpellings} error={errOn("aliases")} onChange={(aliases) => onPatch({ aliases })} />
                    <FieldError message={errText("aliases")} className="mt-1" />
                    {orphaned.length > 0 && (
                      <div className="mt-1.5 flex flex-wrap items-center gap-1.5 text-xs text-amber-700">
                        <TriangleAlert className="h-3.5 w-3.5" />{tg.orphaned(orphaned)}
                        <Button variant="soft" size="xs" onClick={() => onPatch({ aliases: [...(d.aliases ?? []), ...orphaned] })}><Plus className="h-3 w-3" />{tg.addAliases}</Button>
                      </div>
                    )}
                  </div>
                </div>
                {showCustomTags && (
                  <div className="grid grid-cols-1 gap-3 rounded-lg border border-stone-200/75 bg-stone-50/45 p-3 sm:grid-cols-2">
                    <TextField label={tg.shortLabel} value={d.short_label} onChange={(v) => onPatch({ short_label: v })} error={errOn("short_label")} errorText={errText("short_label")} placeholder={tg.shortLabelPlaceholder} />
                    <TextField label={tg.tag} value={d.brief_tag} onChange={(v) => onPatch({ brief_tag: v })} error={errOn("brief_tag")} errorText={errText("brief_tag")} placeholder={tg.tagPlaceholder} />
                  </div>
                )}
                <div className="min-w-0">
                  <LabelRow htmlFor={descId} label={tg.descLabel} tooltip={tg.descTip} />
                  {d.description.includes("\n")
                    ? <Textarea id={descId} rows={2} value={d.description} error={errOn("description")} onChange={(e) => onPatch({ description: e.target.value })} placeholder={tg.descPlaceholder} className="resize-none rounded-lg px-2.5 py-1.5 text-sm" />
                    : <Input id={descId} size="sm" value={d.description} error={errOn("description")} onChange={(e) => onPatch({ description: e.target.value })} placeholder={tg.descPlaceholder} title={d.description || undefined} />}
                  <FieldError message={errText("description")} className="mt-1" />
                </div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  {toggleCards.map((c) => (
                    <div key={c.key} className={`rounded-lg border px-3.5 py-3 ${errOn(c.key) ? "border-rose-300 bg-rose-50/30" : "border-stone-200/80 bg-stone-50/50"}`}>
                      <div className="flex min-h-7 items-center justify-between gap-2"><span className="text-sm font-medium text-stone-900">{c.title}</span>{c.control}</div>
                      <p className="mt-1 text-xs leading-relaxed text-stone-500">{c.desc}</p>
                      <FieldError message={errText(c.key)} className="mt-1" />
                    </div>
                  ))}
                </div>
                {(errOn("id") || errOn("inbox_dir") || errOn("is_default") || (error && !errField)) && <FieldError message={error?.message} className="mt-1" />}
              </div>
            ) : activeTab === "wechat" ? (
              <div className="space-y-3 px-5 py-4">{wechatEditor}</div>
            ) : activeCollectorType ? (
              <div className="px-5 py-4">
                {schema[activeCollectorType] ? (
                  <CollectorBlock key={activeCollectorType} type={activeCollectorType} domainId={d.id} domainLabel={d.label || d.id} schema={schema[activeCollectorType]} value={sources?.[activeCollectorType]} savedValue={savedSources?.[activeCollectorType]} discovery={discovery} onRefreshDiscovery={() => void refreshDiscovery()}
                    onRegisterPreSave={activeCollectorType === "mail" ? registerPreSave : undefined}
                    errorKey={errField?.startsWith(`sources.${activeCollectorType}`) ? errField.slice(`sources.${activeCollectorType}`.length + 1) || "*" : null} errorMessage={error?.message}
                    onChange={(v) => { onCollector(activeCollectorType, v); if (v === undefined) { const rem = allConfiguredTypes.filter((t) => t !== activeCollectorType); onTabChange(rem[0] ? `collector:${rem[0]}` : "wechat"); } }} />
                ) : <div className="rounded-xl border border-stone-200/90 bg-white px-4 py-3 text-xs text-stone-500">{tg.unknownCollector(<span className="font-mono text-stone-700">{activeCollectorType}</span>)}</div>}
              </div>
            ) : null}
          </div>

          <div className="shrink-0 border-t border-stone-100 bg-white px-5 py-3">
            {error && <ErrorAlert className="mb-2.5">{error.message}</ErrorAlert>}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs text-stone-500">
                {isDirty ? <span className="inline-flex items-center gap-1.5 font-medium text-amber-700"><StatusDot warn />{tg.thisDirty}</span>
                  : anyDirty ? <span className="inline-flex items-center gap-1.5 text-amber-700"><span className="h-1.5 w-1.5 rounded-full bg-amber-400" />{tg.otherDirty}</span> : null}
              </span>
              <div className="flex items-center gap-1.5">
                <Button variant={anyDirty ? "secondary" : "primary"} size="sm" onClick={onClose}>{anyDirty ? tg.closeDraft : tg.done}</Button>
                {anyDirty && <Button variant="primary" size="sm" loading={saving} onClick={() => void handleDialogSave()}>{saving ? tg.saving : tg.saveChanges}</Button>}
              </div>
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}

// ---------------------------------------------------------------------------
// Alias chips & Collectors

function AliasInput({ aliases, inUse, ownSpellings, otherSpellings, error, onChange }: {
  aliases: string[]; inUse: Set<string>; ownSpellings: string[]; otherSpellings: Map<string, string>;
  error?: boolean; onChange: (aliases: string[]) => void;
}) {
  const ta = useT().settings.domains.alias;
  const [val, setVal] = useState("");
  const [err, setErr] = useState("");

  function addParts(parts: string[], tail: string) {
    const next = [...aliases];
    for (let i = 0; i < parts.length; i++) {
      const v = parts[i].trim();
      if (!v) continue;
      const reason = next.some((a) => norm(a) === norm(v)) ? ta.already(v)
        : ownSpellings.some((s) => s && norm(s) === norm(v)) ? ta.own(v)
        : otherSpellings.get(norm(v)) ? ta.taken(v, otherSpellings.get(norm(v)) ?? "") : null;
      if (reason) { setErr(reason); if (next.length !== aliases.length) onChange(next); setVal([...parts.slice(i), tail].join(",")); return; }
      next.push(v);
    }
    if (next.length !== aliases.length) onChange(next);
    setErr(""); setVal(tail);
  }

  return (
    <div>
      <div className={`flex min-h-8 flex-wrap items-center gap-1 rounded-lg border bg-white px-1.5 py-0.5 transition focus-within:ring-2 focus-within:ring-stone-900/10 ${error || err ? "border-rose-300 focus-within:border-rose-500" : "border-stone-200 focus-within:border-stone-900"}`}>
        {aliases.map((a) => (
          <span key={a} className={`inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium ${DOM_CLS.chip} ${DOM_CLS.ring}`}>
            {a}
            {inUse.has(norm(a)) ? (
              <Tooltip content={ta.inUseTip}>
                <span className="inline-flex" tabIndex={0} aria-label={ta.inUseAria(a)}><Lock className="h-3 w-3 opacity-70" /></span>
              </Tooltip>
            ) : (
              <button type="button" onClick={() => onChange(aliases.filter((x) => x !== a))} aria-label={ta.removeAria(a)} className="opacity-60 transition hover:text-rose-600 hover:opacity-100"><X className="h-3 w-3" /></button>
            )}
          </span>
        ))}
        <input
          value={val} aria-label={ta.addAria} placeholder={aliases.length ? ta.morePlaceholder : ta.firstPlaceholder}
          onChange={(e) => { setErr(""); /* i18n-ignore: accepts ASCII and full-width commas */ if (/[,，]/.test(e.target.value)) { const parts = e.target.value.split(/[,，]/); const tail = parts.pop() ?? ""; addParts(parts, tail); } else setVal(e.target.value); }}
          onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); addParts([val], ""); } else if (e.key === "Escape") { setVal(""); setErr(""); } }}
          onBlur={() => { if (val.trim()) addParts([val], ""); }}
          className="min-w-[6rem] flex-1 bg-transparent px-1 py-0.5 text-sm text-stone-900 placeholder:text-stone-400 focus:outline-none"
        />
      </div>
      <FieldError message={err} className="mt-1" />
    </div>
  );
}

/** A freshly added collector: enabled unless its CLI is not installed yet, with its object lists (e.g. mail accounts) present but empty. */
function newCollectorValue(entry: CollectorSchemaEntry | undefined, enabled = true): Record<string, unknown> {
  const out: Record<string, unknown> = { enabled };
  for (const f of entry?.fields ?? []) if (f.type === "object_list") out[f.key] = [];
  return out;
}

function collectorChipInfo(type: string, entry: CollectorSchemaEntry | undefined, value: Record<string, unknown> | undefined): { ok: boolean; warn?: boolean; label: string; meta?: string } {
  const baseLabel = entry?.label ?? type;
  const on = value?.enabled !== false;
  if (type === "mail" && Array.isArray(value?.accounts)) {
    const accounts = value.accounts as Item[];
    const active = accounts.filter((a) => a.enabled !== false);
    if (accounts.length === 0) return { ok: false, warn: on, label: baseLabel, meta: dt().chip.needAccount };
    if (accounts.length === 1) {
      const first = accounts[0];
      const name = (typeof first.label === "string" && first.label.trim()) || (typeof first.username === "string" && first.username.trim()) || (typeof first.id === "string" && first.id.trim()) || dt().chip.oneAccount;
      return { ok: on && active.length > 0, warn: on && active.length === 0, label: `${baseLabel} · ${name}` };
    }
    return {
      ok: on && active.length > 0,
      warn: on && active.length === 0,
      label: baseLabel,
      meta: active.length === accounts.length ? dt().chip.accounts(accounts.length) : dt().chip.activeOf(active.length, accounts.length),
    };
  }
  const f = entry?.fields.find((x) => x.type === "object_list"), list = f && value?.[f.key];
  return { ok: on, label: baseLabel, meta: f && Array.isArray(list) ? dt().chip.items(list.length, f.item_noun ?? "") : undefined };
}

function scopeSummary(type: string, value: Record<string, unknown>, scopeFields: CollectorField[]): string {
  const arr = (k: string) => (Array.isArray(value[k]) ? value[k].filter((x) => String(x).trim()).length : 0);
  const boolOn = (k: string, def: boolean) => (value[k] === undefined ? def : value[k] === true);
  const m = dt().scope;
  if (type === "feishu") {
    const p = [boolOn("collect_recent_messages", true) && m.recentMessages, boolOn("collect_flags", true) && m.flags, boolOn("collect_tasks", false) && m.tasks, boolOn("collect_shortcuts", false) && m.shortcuts, boolOn("collect_mail", false) && m.mail, arr("watch_chat_ids") > 0 && m.watchChats(arr("watch_chat_ids"))].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  if (type === "wecom") {
    const p = [boolOn("collect_todos", true) && m.wecomTodos, boolOn("collect_schedules", true) && m.wecomSchedules, boolOn("collect_meetings", true) && m.wecomMeetings, boolOn("collect_sessions", true) && m.wecomSessions, boolOn("collect_approvals", false) && m.wecomApprovals, boolOn("stream_enabled", false) && m.wecomStreamOn].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  if (type === "github") {
    const p = [arr("repos") > 0 && m.repos(arr("repos")), arr("local_repo_roots") > 0 && m.localDirs(arr("local_repo_roots"))].filter(Boolean);
    return p.length ? p.join(" · ") : m.githubDefault;
  }
  if (type === "dingtalk") {
    const p = [boolOn("stream_enabled", true) && m.streamOn, typeof value.union_id === "string" && value.union_id.trim() && m.unionId].filter(Boolean);
    return p.length ? p.join(" · ") : m.default;
  }
  const locals = arr("local_repo_roots");
  return locals > 0 ? m.localSet(locals) : scopeFields.length === 1 && scopeFields[0].key === "local_repo_roots" ? m.localOptional : m.default;
}

function CollectorBlock({ type, domainId, domainLabel, schema, value, savedValue, discovery, onRefreshDiscovery, onRegisterPreSave, errorKey, errorMessage, onChange }: {
  type: string; domainId: string; domainLabel: string; schema: CollectorSchemaEntry;
  value: Record<string, unknown> | undefined; savedValue?: Record<string, unknown>; discovery: SourceDiscovery | null; onRefreshDiscovery: () => void;
  onRegisterPreSave?: (fn: (() => Promise<boolean>) | null) => void;
  errorKey: string | null; errorMessage?: string; onChange: (v: Record<string, unknown> | undefined) => void;
}) {
  const label = schema.label || type;
  const { confirm, dialog } = useConfirm();
  const tc = useT().settings.domains.collector;
  // Nested lists (mail accounts) get their own list editor below the flat fields.
  const fields = schema.fields.filter((f) => f.key !== "enabled" && f.type !== "object_list");
  const listFields = schema.fields.filter((f) => f.type === "object_list");
  const connectFields = fields.filter((f) => !f.advanced && f.section !== "scope");
  const scopeFields = fields.filter((f) => !f.advanced && f.section === "scope");
  const advancedFields = fields.filter((f) => f.advanced);
  const hasScopeError = Boolean(errorKey && scopeFields.some((f) => f.key === errorKey));
  const hasAdvancedError = Boolean(errorKey && advancedFields.some((f) => f.key === errorKey));
  const [scopeOpen, setScopeOpen] = useState(hasScopeError), [advancedOpen, setAdvancedOpen] = useState(hasAdvancedError);
  const [testing, setTesting] = useState(false), [testResult, setTestResult] = useState<StatusMsg>(null);
  useEffect(() => { if (hasScopeError) setScopeOpen(true); }, [hasScopeError]);
  useEffect(() => { if (hasAdvancedError) setAdvancedOpen(true); }, [hasAdvancedError]);
  if (!value) return <div className="flex items-center justify-between gap-2 rounded-lg border border-stone-200/90 bg-white px-3 py-2"><span className="text-xs font-medium text-stone-500">{label}</span><Button variant="soft" size="xs" onClick={() => onChange({ enabled: true })}><Plus className="h-3 w-3" />{tc.add(label)}</Button></div>;

  const enabled = value.enabled !== false, known = new Set(["enabled", ...schema.fields.map((f) => f.key)]), extraKeys = Object.keys(value).filter((k) => !known.has(k));
  const configuredService = typeof value.keychain_service === "string" ? value.keychain_service.trim() : "";
  const defaultService = `zeno-${domainId || "domain"}-${type}-${type === "dingtalk" || type === "wecom" ? "secret" : "token"}`;
  const gitlabBase = type === "gitlab" && typeof value.base_url === "string" ? value.base_url.trim().replace(/\/+$/, "") : "";
  const tokenUrl = gitlabBase ? `${gitlabBase}/-/user_settings/personal_access_tokens?name=Zeno&scopes=read_api`
    : type === "cnb" ? "https://cnb.cool/profile/tokens" : type === "github" ? "https://github.com/settings/tokens/new?description=Zeno&scopes=repo,read:user,notifications" : type === "dingtalk" ? "https://open-dev.dingtalk.com" : type === "wecom" ? "https://work.weixin.qq.com/wework_admin/frame" : undefined;

  const setField = (key: string, v: unknown) => { const next = { ...value }; if (v === undefined) delete next[key]; else next[key] = v; onChange(next); setTestResult(null); };
  async function runTest() {
    setTesting(true); setTestResult(null);
    try { setTestResult({ ok: true, text: (await testSourceCollector(type, value!)).message || tc.testOk }); }
    catch (err) { setTestResult({ ok: false, text: errMsg(err, tc.testFailed) }); }
    finally { setTesting(false); }
  }
  async function remove() {
    // Mail: name the Keychain items the accounts point to so removing the collector never orphans them silently.
    const secrets = type === "mail" && Array.isArray(value?.accounts) ? await configuredMailKeychainItems(domainId, value.accounts as Item[]) : [];
    const listed = secrets.length ? tc.secretsListed(secrets) : "";
    if (!(await confirm({ title: tc.removeTitle(domainLabel, label), description: tc.removeDesc(listed), confirmText: tc.removeConfirm, tone: "danger" }))) return;
    onChange(undefined);
    if (secrets.length && await confirm({
      title: tc.removeSecretsTitle(secrets.length),
      description: tc.removeSecretsDesc(secrets.map((x) => x.service), isWindowsPlatform(window.zenoDesktop?.platform)),
      confirmText: tc.removeSecretsConfirm, cancelText: tc.keep, tone: "danger",
    })) {
      await Promise.all(secrets.map((x) => saveSourceKeychainToken({ keychain_service: x.service, clear: true }).catch(() => null)));
    }
  }
  const renderField = (f: CollectorField) => (
    <CollectorFieldInput key={f.key} field={f} collectorType={type} collectorValue={value} discovery={discovery} value={value[f.key]} enabled={enabled} error={errorKey === f.key ? errorMessage || tc.invalid : null} onChange={(v) => setField(f.key, v)} />
  );
  const renderItemField = (lf: CollectorField) => (f: CollectorField, item: Item, v: unknown, error: string | null, onItem: (v: unknown) => void) => (
    <CollectorFieldInput key={f.key} field={f} collectorType={type} collectorValue={item} siblings={lf.item_fields} discovery={discovery} value={v} enabled={enabled && item.enabled !== false} error={error} onChange={onItem} />
  );
  const renderList = (lf: CollectorField) => {
    const items = Array.isArray(value[lf.key]) ? (value[lf.key] as Item[]) : [];
    const saved = Array.isArray(savedValue?.[lf.key]) ? (savedValue[lf.key] as Item[]) : [];
    const common = { field: lf, items, active: value.enabled === true, errorKey, errorMessage, onChange: (v: Item[]) => setField(lf.key, v), renderField: renderItemField(lf) };
    return type === "mail"
      ? <MailAccountsEditor key={lf.key} {...common} domainId={domainId} savedItems={saved} keychainSupported={discovery?.keychain_supported ?? discovery?.macos ?? true} onRegisterPreSave={onRegisterPreSave} />
      : (
        <div key={lf.key} className="space-y-1.5">
          <div className="text-xs font-medium text-stone-600">{lf.label}</div>
          {lf.help && <div className="text-xs leading-relaxed text-stone-400">{lf.help}</div>}
          <ObjectListEditor {...common} savedKeys={new Set(saved.map((x) => String(x[lf.item_key ?? "id"] ?? "")).filter(Boolean))} />
        </div>
      );
  };

  const mailAccounts = type === "mail" && Array.isArray(value.accounts) ? (value.accounts as Item[]) : null;
  const mailActiveCount = mailAccounts ? mailAccounts.filter((a) => a.enabled !== false).length : 0;

  return (
    <div className="space-y-3">
      {dialog}
      {/* Flat tab control bar — avoids repeating the selected tab title or wrapping everything in a nested card */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs text-stone-500">
          {type === "mail" ? (
            <>
              <Tooltip content={tc.readOnlyTip}>
                <span>
                  <Badge tone="neutral" ring>
                    <ShieldCheck className="h-3 w-3 text-emerald-600" />{tc.readOnly}
                  </Badge>
                </span>
              </Tooltip>
              <span>
                {mailAccounts && mailAccounts.length > 0
                  ? tc.mailAccounts(mailActiveCount, mailAccounts.length)
                  : tc.mailNoWrite}
              </span>
            </>
          ) : (
            <>
              {type === "dingtalk" && <Badge tone="warn">Beta</Badge>}
              <span>{enabled ? tc.enabledHint : tc.disabledHint}</span>
            </>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {type !== "mail" && (
            <Button variant="secondary" size="xs" disabled={testing || (type === "feishu" && discovery != null && !discovery.lark_cli.installed) || (type === "wecom" && discovery != null && !discovery.wecom_cli?.installed)} onClick={() => void runTest()}>
              <PlugZap className={`h-3 w-3 ${testing ? "animate-pulse" : ""}`} />{testing ? tc.testing : tc.testConnection}
            </Button>
          )}
          <Switch checked={enabled} onCheckedChange={(v) => setField("enabled", v)} label={enabled ? tc.enabled : tc.disabled} />
          <Tooltip content={tc.removeTip(label)}>
            <Button variant="danger-ghost" size="icon-xs" onClick={() => void remove()} aria-label={tc.removeTip(label)}>
              <Trash2 className="h-3.5 w-3.5" />
            </Button>
          </Tooltip>
        </div>
      </div>

      {testResult && (
        <div className={`flex items-center gap-1.5 rounded-lg border px-3 py-2 text-xs ${testResult.ok ? "border-emerald-200/80 bg-emerald-50/75 text-emerald-800" : "border-rose-200/80 bg-rose-50/75 text-rose-700"}`}>
          {testResult.ok ? <Check className="h-3.5 w-3.5 shrink-0" /> : <TriangleAlert className="h-3.5 w-3.5 shrink-0" />}<span>{testResult.text}</span>
        </div>
      )}
      {errorKey === "*" && <FieldError message={errorMessage} />}

      <div className={`space-y-3 ${enabled ? "" : "opacity-60"}`}>
        {connectFields.length > 0 && (
          <div className={`grid grid-cols-1 gap-x-4 gap-y-3 rounded-xl border bg-white p-4 md:grid-cols-2 ${errorKey && connectFields.some((f) => f.key === errorKey) ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90"}`}>
            {connectFields.map(renderField)}
          </div>
        )}
        {listFields.map(renderList)}
        {type === "feishu" && (
          discovery === null
            ? <Skeleton className="h-16 w-full rounded-xl" />
            : <FeishuAuthBanner domainId={domainId} profile={typeof value.profile === "string" ? value.profile.trim() : ""} larkInstalled={discovery.lark_cli.installed} profiles={discovery.lark_cli.profiles ?? []} onSelectProfile={(p) => onChange({ ...value, profile: p, enabled: true })} onRefreshDiscovery={onRefreshDiscovery} />
        )}
        {type === "wecom" && (
          discovery === null
            ? <Skeleton className="h-16 w-full rounded-xl" />
            : <WecomAuthBanner domainId={domainId} profile={typeof value.profile === "string" ? value.profile.trim() : ""} configDir={typeof value.config_dir === "string" ? value.config_dir.trim() : ""} installed={discovery.wecom_cli?.installed ?? false} profiles={discovery.wecom_cli?.profiles ?? []} onSelectProfile={(p) => onChange({ ...value, profile: p, enabled: true })} onRefreshDiscovery={onRefreshDiscovery} />
        )}
        {schema.fields.some((f) => f.key === "keychain_service") && (type !== "wecom" || value.stream_enabled === true || Boolean(typeof value.bot_id === "string" && value.bot_id.trim())) && (
          <CollectorAuthBanner
            collectorType={type} label={label} keychainSupported={discovery?.keychain_supported ?? discovery?.macos ?? true} ghAuthenticated={discovery?.gh.authenticated ?? false}
            gitCredentialAvailable={type === "cnb" ? Boolean(discovery?.git_credentials?.cnb) : type === "github" ? Boolean(discovery?.git_credentials?.github) : false}
            host={type === "gitlab" && typeof value.base_url === "string" ? value.base_url.trim() : type === "cnb" && typeof value.host === "string" ? value.host.trim() : undefined}
            service={configuredService} defaultService={defaultService} initialConfigured={configuredService ? discovery?.keychain?.[configuredService] : undefined}
            tokenUrl={tokenUrl} onEnsureService={(svc) => setField("keychain_service", svc)}
          />
        )}
      </div>

      {[
        { fields: scopeFields, title: tc.scope, summary: `· ${scopeSummary(type, value, scopeFields)}`, open: scopeOpen, toggle: () => setScopeOpen((v) => !v) },
        { fields: advancedFields, title: tc.advanced(advancedFields.length), open: advancedOpen, toggle: () => setAdvancedOpen((v) => !v) },
      ].map((sec) => sec.fields.length > 0 && (
        <CollapsibleSection key={sec.title} title={sec.title} summary={sec.summary} open={sec.open} onToggle={sec.toggle}>
          <div className={`grid grid-cols-1 gap-x-4 gap-y-3 bg-white px-4 py-3.5 md:grid-cols-2 ${enabled ? "" : "opacity-60"}`}>{sec.fields.map(renderField)}</div>
        </CollapsibleSection>
      ))}
      {extraKeys.length > 0 && <div className="px-1 text-xs text-stone-400">{tc.extraKeys(extraKeys)}</div>}
    </div>
  );
}

const isEmptyValue = (v: unknown) => v === undefined || v === null || v === "" || (Array.isArray(v) && v.length === 0);

function CollectorFieldInput({ field: f, collectorType, collectorValue, siblings, discovery, value, enabled, error, onChange }: {
  field: CollectorField; collectorType: string; collectorValue: Record<string, unknown>; siblings?: CollectorField[];
  discovery: SourceDiscovery | null; value: unknown; enabled: boolean; error: string | null; onChange: (v: unknown) => void;
}) {
  const id = useId();
  const tc = useT().settings.domains.collector;
  const showErr = error ?? (enabled && f.required && isEmptyValue(value) && f.type !== "bool" ? tc.required : null);
  const help = f.help ? <div className="mt-1 text-xs leading-relaxed text-stone-400">{f.help}</div> : null;

  if (f.type === "bool") return <div className="min-w-0"><div className={`flex h-7 items-center ${error ? "rounded-md ring-2 ring-rose-300" : ""}`}><Switch checked={value === undefined ? f.default === true : value === true} onCheckedChange={onChange} label={f.label} />{f.required && <span className="ml-0.5 text-xs text-rose-500">*</span>}</div>{help}<FieldError message={error} className="mt-1" /></div>;
  if (f.type === "string_list") {
    const list = Array.isArray(value) ? value.map(String) : [];
    const suggestedRepos = f.key === "repos" ? (collectorType === "cnb" ? discovery?.git_remotes?.cnb_repos : collectorType === "github" ? discovery?.git_remotes?.github_repos : []) ?? [] : [];
    return (
      <div className="min-w-0 md:col-span-2">
        <LabelRow htmlFor={id} label={f.label} required={f.required} />
        {collectorType === "feishu" && f.key === "watch_chat_ids" && <FeishuChatPicker profile={typeof collectorValue.profile === "string" ? collectorValue.profile.trim() : ""} selected={list} onChange={onChange} />}
        {suggestedRepos.length > 0 && (
          <div className="mb-1.5 flex flex-wrap items-center gap-1.5">
            <span className="text-xs text-stone-500">{tc.repoQuickPick}</span>
            {suggestedRepos.map((repo) => {
              const active = list.includes(repo);
              return <button key={repo} type="button" onClick={() => onChange(active ? list.filter((x) => x !== repo) : [...list, repo])} className={`rounded-md border px-2 py-0.5 font-mono text-xs transition-colors ${active ? "border-stone-900 bg-stone-900 text-white" : "border-stone-200 bg-stone-50 text-stone-600 hover:border-stone-300 hover:bg-stone-100"}`}>{active ? `✓ ${repo}` : `+ ${repo}`}</button>;
            })}
          </div>
        )}
        <StringListInput id={id} value={list} placeholder={f.placeholder} error={!!showErr} onChange={onChange} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }
  if (f.options && f.type === "string") {
    const opts = visibleOptions(f, collectorValue, siblings ?? []);
    const fallback = typeof f.default === "string" ? f.default : opts.find((o) => !o.disabled)?.value ?? "";
    const cur = typeof value === "string" && value ? value : fallback;
    return (
      <div className="min-w-0">
        <LabelRow label={f.label} required={f.required} />
        <Select value={cur} onValueChange={(v) => onChange(v)} aria-label={f.label} triggerClassName="h-8 w-full text-sm"
          options={opts.map((o) => ({ value: o.value, label: o.disabled && o.hint ? dt().optionWithHint(o.label, o.hint) : o.label, description: o.disabled ? undefined : o.hint, disabled: o.disabled }))} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }
  if (f.type === "int") {
    return (
      <div className="min-w-0">
        <LabelRow htmlFor={id} label={f.label} required={f.required} />
        <Input id={id} size="sm" type="number" inputMode="numeric" step={1} error={!!showErr} placeholder={f.placeholder} aria-invalid={!!showErr || undefined} value={typeof value === "number" ? String(value) : typeof value === "string" ? value : ""}
          onChange={(e) => { const r = e.target.value.trim(); if (!r) onChange(undefined); else { const n = Number(r); onChange(Number.isFinite(n) ? Math.trunc(n) : r); } }} />
        {help}<FieldError message={showErr} className="mt-1" />
      </div>
    );
  }

  const str = typeof value === "string" ? value : value == null ? "" : String(value);
  const masked = MASK_RE.test(str);
  const isFeishuProfile = collectorType === "feishu" && f.key === "profile", isGitlabBase = collectorType === "gitlab" && f.key === "base_url";
  const quickPick = isGitlabBase
    ? { label: tc.gitlabFound, selected: str.trim().replace(/\/+$/, ""), items: (discovery?.git_remotes?.gitlab_hosts ?? []).filter((h) => /^https?:\/\/[^/\s]+/i.test(h.trim())).map((h) => ({ value: h, label: h })) }
    : isFeishuProfile ? { label: tc.larkLoggedIn, selected: str.trim(), items: (discovery?.lark_cli.profiles ?? []).map((p) => ({ value: p.name, label: p.name })) } : null;

  return (
    <div className={`min-w-0 ${isFeishuProfile || isGitlabBase ? "md:col-span-2" : ""}`}>
      <LabelRow htmlFor={id} label={f.label} required={f.required} />
      <div className="relative">
        <Input id={id} size="sm" value={str} error={!!showErr} placeholder={f.placeholder} aria-invalid={!!showErr || undefined} onFocus={(e) => masked && e.target.select()} onChange={(e) => onChange(e.target.value)} className={masked ? "pr-16 text-stone-400" : ""} />
        {masked && <span className="pointer-events-none absolute top-1/2 right-2 inline-flex -translate-y-1/2 items-center gap-1 text-xs text-stone-400"><Lock className="h-3 w-3" />{tc.masked}</span>}
      </div>
      {quickPick && quickPick.items.length > 0 && (
        <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
          <span className="text-xs text-stone-500">{quickPick.label}</span>
          <QuickPickChips items={quickPick.items} selected={quickPick.selected} onPick={(v) => onChange(v)} className="font-mono" />
        </div>
      )}
      {isFeishuProfile && discovery && !discovery.lark_cli.installed && <div className="mt-1 text-xs text-amber-600">{tc.larkMissing}</div>}
      {masked && <div className="mt-1 text-xs text-stone-400">{tc.maskedHint}</div>}
      {help}<FieldError message={showErr} className="mt-1" />
    </div>
  );
}

function FeishuChatPicker({ profile, selected, onChange }: { profile: string; selected: string[]; onChange: (next: string[]) => void }) {
  const tch = useT().settings.domains.chats;
  const [loading, setLoading] = useState(false), [open, setOpen] = useState(false), [chats, setChats] = useState<FeishuChatItem[]>([]), [query, setQuery] = useState(""), [err, setErr] = useState("");
  async function loadChats() {
    if (!profile) { setErr(tch.needProfile); return; }
    setLoading(true); setErr("");
    try { setChats((await fetchFeishuChats(profile)).chats || []); setOpen(true); }
    catch (e) { setErr(errMsg(e, tch.fetchFailed)); }
    finally { setLoading(false); }
  }
  const q = norm(query), filtered = q ? chats.filter((c) => c.name.toLowerCase().includes(q) || c.chat_id.toLowerCase().includes(q)) : chats;
  return (
    <div className="mb-2 space-y-1.5">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="soft" size="xs" disabled={loading} onClick={() => void loadChats()}>
          <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />{loading ? tch.fetching : chats.length > 0 ? tch.refresh : tch.fetch}
        </Button>
        {chats.length > 0 && <button type="button" onClick={() => setOpen((v) => !v)} className="text-xs text-stone-500 hover:text-stone-800">{open ? tch.collapse : tch.expand(chats.length)}</button>}
      </div>
      <FieldError message={err} />
      {open && chats.length > 0 && (
        <div className="rounded-lg border border-stone-200 bg-stone-50/60 p-2">
          <Input size="sm" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={tch.searchPlaceholder} className="mb-2 bg-white" />
          <div className="max-h-44 space-y-1 overflow-y-auto pr-1">
            {filtered.map((c) => {
              const checked = selected.includes(c.chat_id);
              return (
                <label key={c.chat_id} className={`flex cursor-pointer items-center justify-between gap-2 rounded-md px-2 py-1 text-xs transition-colors ${checked ? "bg-stone-900 text-white" : "bg-white text-stone-700 hover:bg-stone-100"}`}>
                  <span className="flex min-w-0 items-center gap-2">
                    <input type="checkbox" checked={checked} onChange={() => onChange(checked ? selected.filter((x) => x !== c.chat_id) : [...selected, c.chat_id])} className="sr-only" />
                    <span className="truncate font-medium">{c.name}</span>
                  </span>
                  <span className={`shrink-0 font-mono text-xs ${checked ? "text-stone-300" : "text-stone-400"}`}>{c.chat_id}</span>
                </label>
              );
            })}
            {filtered.length === 0 && <div className="py-2 text-center text-xs text-stone-400">{tch.noMatch}</div>}
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Auth banners (Feishu & Keychain collectors sharing useAuthState / ConnectedBar / PendingLinkBox / ExtLink)

function FeishuAuthBanner({ domainId, profile, larkInstalled, profiles, onSelectProfile, onRefreshDiscovery }: {
  domainId: string; profile: string; larkInstalled: boolean; profiles: LarkProfileInfo[];
  onSelectProfile: (profile: string) => void; onRefreshDiscovery: () => void;
}) {
  const tf = useT().settings.domains.feishu;
  const [switching, setSwitching] = useState(false), [showManual, setShowManual] = useState(false), [manualInput, setManualInput] = useState(profile);
  const [initializing, setInitializing] = useState(false), [authUrl, setAuthUrl] = useState(""), [initUrl, setInitUrl] = useState("");
  const [localAuthed, setLocalAuthed] = useState<{ profile: string; userName: string } | null>(null);
  const { statusMsg, setStatusMsg, busy: authing, timerRef, run } = useAuthState();
  const { copied, copy } = useCopyFeedback(1800);

  const matched = profiles.find((p) => p.name === profile);
  const isAuthed = Boolean(profile && (matched?.authenticated || localAuthed?.profile === profile));
  const displayUser = (localAuthed?.profile === profile ? localAuthed.userName : "") || matched?.user_name || "";

  const runBrowserAuth = (targetProfile: string) => {
    const p = targetProfile.trim() || "default";
    onSelectProfile(p); setAuthUrl("");
    return run(async () => {
      const start = await startFeishuAuth(p);
      setAuthUrl(start.verification_url);
      window.open(start.verification_url, "_blank", "noopener,noreferrer");
      const done = await completeFeishuAuth(p, start.device_code);
      setAuthUrl(""); setSwitching(false); setLocalAuthed({ profile: p, userName: done.user_name || "" }); onRefreshDiscovery();
      setStatusMsg({ ok: true, text: tf.authOk(done.user_name || "", p) });
    }, tf.authFailed, () => setAuthUrl(""));
  };

  async function runCreateAppInit() {
    setInitializing(true); setInitUrl(""); setStatusMsg(null);
    try {
      const start = await startFeishuInit({ name: profiles.length === 0 ? "default" : domainId || "work", brand: "feishu" });
      if (start.done) { setInitializing(false); onSelectProfile(start.profile); onRefreshDiscovery(); void runBrowserAuth(start.profile); return; }
      setInitUrl(start.verification_url); window.open(start.verification_url, "_blank", "noopener,noreferrer");
      const poll = () => {
        timerRef.current = window.setTimeout(async () => {
          try {
            const st = await getFeishuInitStatus(start.session_id);
            if (st.status === "done") {
              setInitializing(false); setInitUrl(""); onSelectProfile(st.profile); onRefreshDiscovery();
              setStatusMsg({ ok: true, text: tf.appCreated(st.profile) });
              void runBrowserAuth(st.profile);
            } else if (st.status === "error") { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: st.error || tf.appCreateFailed }); }
            else poll();
          } catch (err) { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: errMsg(err, tf.initStatusFailed) }); }
        }, 2000);
      };
      poll();
    } catch (e) { setInitializing(false); setInitUrl(""); setStatusMsg({ ok: false, text: errMsg(e, tf.initStartFailed) }); }
  }

  if (!larkInstalled) {
    const installCmd = "npm install -g @larksuite/cli";
    return (
      <div className="space-y-2 rounded-lg border border-amber-200/80 bg-amber-50/70 p-3 text-xs text-amber-900">
        <div className="flex flex-wrap items-center justify-between gap-2"><span className="font-medium">{tf.notInstalled}</span><Button variant="soft" size="xs" onClick={onRefreshDiscovery}><RefreshCw className="h-3 w-3" />{tf.redetect}</Button></div>
        <div className="flex flex-wrap items-center gap-1.5 rounded-md border border-amber-200/90 bg-white px-2.5 py-1.5 font-mono text-xs text-stone-800">
          <code className="flex-1 select-all">{installCmd}</code>
          <button type="button" onClick={() => copy(installCmd)} className="inline-flex shrink-0 items-center gap-1 font-sans text-xs font-medium text-indigo-600 transition hover:text-indigo-700">
            <CopyIcon copied={copied} className="h-3 w-3" />
            <span>{copied ? tf.copied : tf.copyCmd}</span>
          </button>
        </div>
        <div className="text-xs text-amber-800/80">{tf.installHint}</div>
      </div>
    );
  }
  if (isAuthed && !switching && !authing && !initializing) {
    return (
      <ConnectedBar
        title={tf.connected(displayUser)} subtitle={<span className="font-mono">· {profile}</span>} statusMsg={statusMsg}
        actions={<><Button variant="ghost" size="xs" onClick={() => void runBrowserAuth(profile)}>{tf.reauth}</Button><Button variant="ghost" size="xs" onClick={() => setSwitching(true)}>{tf.switchAccount}</Button></>}
      />
    );
  }

  const busy = authing || initializing;
  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-4">
      {profile && !switching ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Button variant="primary" size="sm" disabled={busy} onClick={() => void runBrowserAuth(profile)}><KeyRound className="h-3.5 w-3.5" />{authing ? tf.waitingAuth : tf.browserAuth(profile)}</Button>
          <button type="button" onClick={() => setSwitching(true)} className="text-xs text-stone-500 hover:text-stone-900 hover:underline">{tf.switchAccount}</button>
        </div>
      ) : (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            {profiles.length > 0 ? profiles.map((p, idx) => (
              <Button key={p.name} variant={idx === 0 ? "primary" : "soft"} size="sm" disabled={busy} onClick={() => {
                if (p.authenticated) { onSelectProfile(p.name); setSwitching(false); setStatusMsg({ ok: true, text: tf.connectedProfile(p.user_name, p.name) }); }
                else void runBrowserAuth(p.name);
              }}>
                <KeyRound className="h-3.5 w-3.5" />{p.authenticated ? tf.connectProfile(p.user_name, p.name) : tf.authProfile(p.name)}
              </Button>
            )) : (
              <Button variant="primary" size="sm" disabled={busy} onClick={() => void runCreateAppInit()}><KeyRound className="h-3.5 w-3.5" />{initializing ? tf.waitingScan : tf.scanCreate}</Button>
            )}
          </div>
          <div className="flex items-center gap-2.5 text-xs text-stone-500">
            {profiles.length > 0 && <button type="button" disabled={busy} onClick={() => void runCreateAppInit()} className="hover:text-stone-900 hover:underline">{tf.newConnection}</button>}
            <button type="button" onClick={() => { setManualInput(profile); setShowManual((v) => !v); }} className="hover:text-stone-900 hover:underline">{showManual ? tf.hideManual : tf.manualProfile}</button>
            {switching && profile && <button type="button" onClick={() => setSwitching(false)} className="hover:text-stone-900">{tf.cancel}</button>}
          </div>
        </div>
      )}
      {initUrl && <PendingLinkBox text={tf.initPending} url={initUrl} linkLabel={tf.reopenPage} />}
      {authUrl && <PendingLinkBox text={tf.authPending} url={authUrl} linkLabel={tf.reopenAuth} note={tf.authNote} />}
      {showManual && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Input size="sm" value={manualInput} onChange={(e) => setManualInput(e.target.value)} placeholder={tf.manualPlaceholder} className="min-w-[14rem] flex-1 bg-white font-mono" />
          <Button variant="soft" size="xs" disabled={!manualInput.trim()} onClick={() => { onSelectProfile(manualInput.trim()); setShowManual(false); setSwitching(false); }}>{tf.ok}</Button>
        </div>
      )}
      <StatusLine msg={statusMsg} />
    </div>
  );
}

function CollectorAuthBanner({ collectorType, label, keychainSupported, ghAuthenticated, gitCredentialAvailable, host, service, defaultService, initialConfigured, tokenUrl, onEnsureService }: {
  collectorType: string; label: string; keychainSupported: boolean; ghAuthenticated: boolean; gitCredentialAvailable: boolean;
  host?: string; service: string; defaultService: string; initialConfigured?: boolean; tokenUrl?: string; onEnsureService: (svc: string) => void;
}) {
  const hasOneClick = (collectorType === "github" && (ghAuthenticated || gitCredentialAvailable)) || (collectorType === "cnb" && gitCredentialAvailable);
  const [token, setToken] = useState(""), [configured, setConfigured] = useState<boolean | null>(initialConfigured ?? null), [editing, setEditing] = useState(false);
  const [showGuide, setShowGuide] = useState(false), [showManual, setShowManual] = useState(collectorType !== "github" && !hasOneClick);
  const [clientId, setClientId] = useState(""), [showDeviceInput, setShowDeviceInput] = useState(false);
  const [deviceState, setDeviceState] = useState<{ userCode: string; verificationUri: string } | null>(null);
  const { statusMsg, setStatusMsg, busy: saving, timerRef, run } = useAuthState();
  const tk = useT().settings.domains.auth;
  const tw = useT().settings.domains.wecom;
  const secretLabel = collectorType === "dingtalk" ? "Client Secret" : collectorType === "wecom" ? "Bot Secret" : "Access Token";

  useEffect(() => { setShowGuide(false); }, [collectorType]);

  useEffect(() => { if (collectorType === "cnb" && gitCredentialAvailable && !editing) setShowManual(false); }, [collectorType, gitCredentialAvailable, editing]);
  useEffect(() => {
    const target = service || defaultService;
    if (service && initialConfigured !== undefined) { setConfigured(initialConfigured); return; }
    let cancelled = false;
    getSourceKeychainStatus(target).then((res) => { if (!cancelled && res.ok) setConfigured(res.configured); }).catch(() => {});
    return () => { cancelled = true; };
  }, [service, defaultService, initialConfigured]);

  const ensureSvc = (skip = false) => { const t = service || defaultService; if (!service && !skip) onEnsureService(t); return t; };
  const save = (clear = false) => run(async () => {
    const res = await saveSourceKeychainToken({ keychain_service: ensureSvc(clear), token: clear ? "" : token, clear });
    setConfigured(res.configured); if (!clear) { setToken(""); setEditing(false); }
    setStatusMsg({ ok: true, text: clear ? tk.disconnected : tk.connectedSaved(label) });
  }, tk.keychainFailed);
  const importGh = () => run(async () => {
    const res = await importGithubFromGh(ensureSvc());
    setConfigured(res.configured); setEditing(false);
    setStatusMsg({ ok: true, text: tk.ghConnected(res.username ?? "") });
  }, tk.ghImportFailed);
  const importGitCred = () => {
    if (collectorType !== "cnb" && collectorType !== "gitlab" && collectorType !== "github") return;
    return run(async () => {
      const res = await importGitCredential({ type: collectorType, host, keychain_service: ensureSvc() });
      setConfigured(res.configured); setEditing(false);
      setStatusMsg({ ok: true, text: tk.gitConnected(label, res.username ?? "") });
    }, tk.gitNotFound, () => setShowManual(true));
  };
  const startDeviceFlow = () => run(async () => {
    const targetService = ensureSvc();
    const res = await startGithubDeviceFlow(clientId.trim() || undefined);
    setDeviceState({ userCode: res.user_code, verificationUri: res.verification_uri });
    window.open(res.verification_uri, "_blank", "noopener,noreferrer");
    const poll = (sec: number) => {
      timerRef.current = window.setTimeout(async () => {
        try {
          const p = await pollGithubDeviceFlow({ client_id: res.client_id, device_code: res.device_code, keychain_service: targetService });
          if (p.status === "authorized") { setConfigured(true); setEditing(false); setDeviceState(null); setStatusMsg({ ok: true, text: tk.deviceOk }); }
          else poll(Math.max(p.interval || res.interval || 5, 5));
        } catch (err) { setDeviceState(null); setStatusMsg({ ok: false, text: errMsg(err, tk.devicePollFailed) }); }
      }, sec * 1000);
    };
    poll(Math.max(res.interval || 5, 5));
  }, tk.deviceStartFailed, (msg) => { if (msg.includes("Client ID")) setShowDeviceInput(true); });

  if (configured === true && !editing) {
    return (
      <ConnectedBar
        title={tk.connected(label)} subtitle={tk.inKeychain} statusMsg={statusMsg}
        actions={<><Button variant="ghost" size="xs" onClick={() => setEditing(true)}>{tk.replace}</Button><Button variant="ghost" size="xs" disabled={saving} onClick={() => void save(true)}>{tk.disconnect}</Button></>}
      />
    );
  }

  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-4">
      {collectorType === "github" ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <Button variant="primary" size="sm" disabled={saving} onClick={() => void (ghAuthenticated ? importGh() : gitCredentialAvailable ? importGitCred() : startDeviceFlow())}>
              <KeyRound className="h-3.5 w-3.5" />
              {ghAuthenticated ? (saving ? tk.connecting : tk.ghOneClick) : gitCredentialAvailable ? (saving ? tk.connecting : tk.gitOneClick) : (saving ? tk.starting : tk.deviceConnect)}
            </Button>
            <div className="flex items-center gap-2.5 text-xs text-stone-500">
              {(ghAuthenticated || gitCredentialAvailable) && <button type="button" disabled={saving} onClick={() => void startDeviceFlow()} className="hover:text-stone-900 hover:underline">{tk.deviceShort}</button>}
              <button type="button" onClick={() => setShowManual((v) => !v)} className="hover:text-stone-900 hover:underline">{showManual ? tk.hideToken : tk.pasteToken}</button>
              {editing && <button type="button" onClick={() => setEditing(false)} className="hover:text-stone-900">{tk.cancel}</button>}
            </div>
          </div>
          {showDeviceInput && !deviceState && (
            <div className="space-y-1.5">
              <div className="flex flex-wrap items-center gap-1.5">
                <Input size="sm" value={clientId} onChange={(e) => setClientId(e.target.value)} placeholder={tk.clientIdPlaceholder} className="min-w-[14rem] flex-1 bg-white font-mono" />
                <Button variant="soft" size="xs" disabled={saving || !clientId.trim()} onClick={() => void startDeviceFlow()}>{tk.startAuth}</Button>
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-stone-500">
                <span>{tk.deviceHint}</span>
                <ExtLink href="https://github.com/settings/applications/new" label={tk.createApp} />
              </div>
            </div>
          )}
          {deviceState && (
            <PendingLinkBox
              text={tk.enterCode(<strong className="ml-1 rounded bg-white px-1.5 py-0.5 font-mono text-sm tracking-wider text-indigo-700">{deviceState.userCode}</strong>)}
              url={deviceState.verificationUri} linkLabel={tk.openAuth} note={tk.deviceWaiting}
            />
          )}
        </>
      ) : collectorType === "cnb" && gitCredentialAvailable ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Button variant="primary" size="sm" disabled={saving} onClick={() => void importGitCred()}><KeyRound className="h-3.5 w-3.5" />{saving ? tk.connecting : tk.cnbOneClick}</Button>
          <div className="flex items-center gap-2.5 text-xs text-stone-500">
            <button type="button" onClick={() => setShowManual((v) => !v)} className="hover:text-stone-900 hover:underline">{showManual ? tk.hideToken : tk.pasteToken}</button>
            {editing && <button type="button" onClick={() => setEditing(false)} className="hover:text-stone-900">{tk.cancel}</button>}
          </div>
        </div>
      ) : (
        <div className="flex items-center justify-between gap-2 text-xs">
          <span className="flex items-center gap-1.5 font-medium text-stone-700"><KeyRound className="h-3.5 w-3.5 text-stone-500" />{secretLabel}<span className="font-normal text-stone-400">{tk.autoKeychain}</span></span>
          <div className="flex items-center gap-2.5">
            {(collectorType === "dingtalk" || collectorType === "wecom") && <button type="button" onClick={() => setShowGuide((v) => !v)} className="text-stone-500 hover:text-stone-900 hover:underline">{showGuide ? tk.hideGuide : tk.guide}</button>}
            {(collectorType === "gitlab" || collectorType === "cnb") && <button type="button" disabled={saving} onClick={() => void importGitCred()} className="font-medium text-stone-600 hover:text-stone-900 hover:underline">{tk.importGit}</button>}
            {tokenUrl && <ExtLink href={tokenUrl} label={tk.getToken} />}
            {editing && <button type="button" onClick={() => setEditing(false)} className="text-stone-500 hover:text-stone-900">{tk.cancel}</button>}
          </div>
        </div>
      )}
      {collectorType === "dingtalk" && showGuide && (
        <ol className="list-decimal space-y-1 rounded-md border border-stone-200/80 bg-white px-5 py-2 text-xs leading-relaxed text-stone-600">
          <li>{tk.dingtalk1}</li>
          <li>{tk.dingtalk2(<strong>{tk.dingtalkStream}</strong>)}</li>
          <li>{tk.dingtalk3}</li>
        </ol>
      )}
      {collectorType === "wecom" && showGuide && (
        <ol className="list-decimal space-y-1 rounded-md border border-stone-200/80 bg-white px-5 py-2 text-xs leading-relaxed text-stone-600">
          <li>{tw.botGuide1}</li>
          <li>{tw.botGuide2(<strong>{tw.botGuideWs}</strong>)}</li>
          <li>{tw.botGuide3}</li>
        </ol>
      )}
      {!keychainSupported && <div className="rounded-md border border-amber-200/80 bg-amber-50/70 px-2.5 py-1.5 text-xs text-amber-800">{tk.nonMacos(<code className="font-mono">env_var</code>)}</div>}
      {showManual && (
        <div className="flex flex-wrap items-center gap-1.5">
          <Input size="sm" type="password" value={token} onChange={(e) => setToken(e.target.value)} placeholder={tk.pastePlaceholder(secretLabel)} className="min-w-[14rem] flex-1 bg-white" />
          <Button variant="soft" size="xs" disabled={saving || !token.trim()} onClick={() => void save(false)}>{saving ? tk.saving : tk.save}</Button>
          {collectorType === "github" && tokenUrl && <ExtLink href={tokenUrl} label={tk.generate} className="px-1 text-xs text-indigo-600 hover:text-indigo-700" />}
        </div>
      )}
      <StatusLine msg={statusMsg} />
    </div>
  );
}

function StringListInput({ id, value, placeholder, error, onChange }: { id: string; value: string[]; placeholder?: string; error?: boolean; onChange: (v: string[]) => void }) {
  const tc = useT().settings.domains.collector;
  const [text, setText] = useState(() => value.join("\n"));
  const parse = (t: string) => t.split("\n").map((s) => s.trim()).filter(Boolean);
  useEffect(() => { setText((cur) => (stableStringify(parse(cur)) === stableStringify(value) ? cur : value.join("\n"))); }, [value]);
  return <Textarea id={id} rows={Math.min(6, Math.max(2, text.split("\n").length))} value={text} error={error} placeholder={placeholder ? tc.perLineSuffix(placeholder) : tc.perLine} onChange={(e) => { setText(e.target.value); onChange(parse(e.target.value)); }} className="rounded-lg px-2.5 py-1.5 font-mono text-sm" />;
}

function AddDomainDialog({ domains, reserved, idPattern, idPatternText, usedColors, onAdd, onCancel }: {
  domains: DomainConfig[]; reserved: string[]; idPattern: RegExp | null; idPatternText: string; usedColors: string[]; onAdd: (d: DomainConfig) => void; onCancel: () => void;
}) {
  const tn = useT().settings.domains.add;
  const [label, setLabel] = useState(""), [id, setId] = useState(""), [idTouched, setIdTouched] = useState(false);
  const [inbox, setInbox] = useState(""), [inboxTouched, setInboxTouched] = useState(false), [showAdvanced, setShowAdvanced] = useState(false), [submitted, setSubmitted] = useState(false);
  const [color, setColor] = useState(() => COLOR_SWATCHES.find((c) => !usedColors.includes(c)) ?? COLOR_SWATCHES[0]);
  const autoId = useMemo(() => deriveUniqueDomainId(label, domains, reserved, idPattern), [label, domains, reserved, idPattern]);
  const effectiveId = idTouched ? id : autoId, effectiveInbox = inboxTouched ? inbox : effectiveId ? `inbox/${effectiveId}` : "";
  const idError = useMemo(() => {
    const v = effectiveId.trim();
    if (!v) return tn.idRequired;
    if (idPattern && !idPattern.test(v)) return tn.idPattern(idPatternText);
    if (reserved.some((r) => norm(r) === norm(v))) return tn.reserved(v);
    if (domains.some((d) => norm(d.id) === norm(v))) return tn.idExists(v);
    const clash = domains.find((d) => spellingsOf(d).some((s) => norm(s) === norm(v)));
    return clash ? tn.clash(clash.label || clash.id) : null;
  }, [effectiveId, idPattern, idPatternText, reserved, domains]);
  const labelError = label.trim() ? null : tn.labelRequired, inboxError = effectiveInbox.trim() ? null : tn.inboxRequired;

  function submit() {
    setSubmitted(true);
    if (labelError) return;
    if (idError || inboxError) { setShowAdvanced(true); return; }
    const l = label.trim();
    onAdd({ id: effectiveId.trim(), label: l, short_label: l, brief_tag: l, aliases: [], color, inbox_dir: effectiveInbox.trim(), isolation: "normal", work: false, is_default: false, description: "" });
  }

  return (
    <Dialog open onOpenChange={(next) => !next && onCancel()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex w-[calc(100vw-2rem)] max-w-lg flex-col" aria-label={tn.aria}>
        <div style={domStyle(color)} className="flex flex-col">
          <div className="flex shrink-0 items-center justify-between gap-3 border-b border-stone-100 px-5 py-3.5">
            <div className="flex min-w-0 items-center gap-2.5">
              <ColorPicker value={color} onChange={setColor} used={usedColors} ariaLabel={tn.colorAria} />
              <div className="min-w-0">
                <DialogTitle className="text-base font-semibold text-stone-900">{tn.title}</DialogTitle>
                <DialogDescription className="sr-only">{tn.description}</DialogDescription>
              </div>
            </div>
            <Tooltip content={tn.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onCancel} aria-label={tn.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
          </div>
          <form onSubmit={(e) => { e.preventDefault(); submit(); }}>
            <div className="space-y-3.5 px-5 py-4">
              <TextField label={tn.name} required autoFocus value={label} onChange={setLabel} placeholder={tn.namePlaceholder} error={submitted && !!labelError} errorText={submitted ? labelError : null} />
              <div className="rounded-lg border border-stone-200/80 bg-stone-50/60">
                <button type="button" onClick={() => setShowAdvanced((v) => !v)} className="flex w-full items-center justify-between gap-2 px-3 py-2 text-left text-xs text-stone-500 transition hover:text-stone-900">
                  <span className="flex min-w-0 items-center gap-1.5 truncate">
                    {showAdvanced ? <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
                    {effectiveId ? <span className="truncate">{tn.preview(<span className="font-mono text-stone-700">{effectiveId}</span>, <span className="font-mono text-stone-700">{effectiveInbox}</span>, <span className="mx-1 text-stone-300">·</span>)}</span> : <span>{tn.autoGen}</span>}
                  </span>
                  <span className="shrink-0 font-medium text-stone-500">{showAdvanced ? tn.collapse : tn.customize}</span>
                </button>
                {showAdvanced && (
                  <div className="grid grid-cols-1 gap-3 border-t border-stone-200/70 bg-white px-3 py-3 sm:grid-cols-2">
                    <TextField label="id" required mono value={effectiveId} onChange={(v) => { setIdTouched(true); setId(v); }} placeholder={tn.idPlaceholder} tooltip={dt().idTooltip} error={!!idError && (submitted || idTouched)} errorText={submitted || idTouched ? idError : null} />
                    <TextField label={tn.inbox} required mono value={effectiveInbox} onChange={(v) => { setInboxTouched(true); setInbox(v); }} placeholder="inbox/<id>" error={submitted && !!inboxError} errorText={submitted ? inboxError : null} />
                  </div>
                )}
              </div>
            </div>
            <div className="flex items-center justify-end gap-1.5 border-t border-stone-100 bg-stone-50/50 px-5 py-3">
              <Button variant="secondary" size="sm" onClick={onCancel}>{tn.cancel}</Button>
              <Button variant="primary" size="sm" type="submit" disabled={submitted && !!(labelError || (showAdvanced && (idError || inboxError)))}>{tn.create}</Button>
            </div>
          </form>
        </div>
      </DialogContent>
    </Dialog>
  );
}
