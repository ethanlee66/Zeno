import { useCallback, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import {
  Check, ChevronDown, ChevronRight, ExternalLink, Eye, EyeOff, Folder, HelpCircle,
  Info, KeyRound, Lock, Mail, PlugZap, Plus, RefreshCw, Server, SlidersHorizontal,
  Trash2, TriangleAlert, X,
} from "lucide-react";
import {
  ApiError, fetchMailStatus, getSourceKeychainStatus, saveSourceKeychainToken,
  testMailAccount, type MailTestResult,
} from "../../api";
import { allMessages, tr, useT } from "../../i18n";
import type { CollectorField, DomainId, MailAccountStatus } from "../../types";
import { errMsg, formatShortTime } from "../../utils/common";
import { isWindowsPlatform } from "../../utils/shortcuts";
import { FieldError, StatusDot } from "../FormBits";
import {
  Badge, Button, Input, Popover, PopoverContent, PopoverTrigger,
  SegmentedControl, Switch, Tooltip, useConfirm, type BadgeTone,
} from "../ui";
import {
  normalizeItem, objectListError, parseItemErrorKey, slugKey, uniqueKey, type Item,
} from "./ObjectListEditor";

/** Minimal, guided mail accounts editor: 2–3 core fields up front, smart domain auto-detection, auto-Keychain save, and one collapsed "More settings" drawer. */

const ID_RE = /^[a-z0-9][a-z0-9_-]{0,31}$/;
/** Same rule as the backend's 10 s per-mailbox test limit (shown before the server would answer 429). */
const TEST_COOLDOWN_MS = 10_000;
const mt = () => tr().sources.mail;
const pt = () => tr().sources.mail.presets;

/** Mirrors `sources::mail_keychain_service`: `zeno-mail-<domain ≤ 20>-<account>`. */
export const mailKeychainService = (domain: DomainId, account: string) =>
  `zeno-mail-${domain.trim().slice(0, 20).replace(/-+$/, "")}-${account.trim()}`;
const str = (v: unknown) => (typeof v === "string" ? v.trim() : "");
const rawStr = (v: unknown) => (typeof v === "string" ? v : "");
const num = (v: unknown, fallback: number) => (typeof v === "number" && Number.isFinite(v) ? v : fallback);
const strList = (v: unknown) => (Array.isArray(v) ? v.map(String).map((s) => s.trim()).filter(Boolean) : []);

export const mailServiceFor = (domain: DomainId, item: Item) =>
  str(item.keychain_service) || (ID_RE.test(str(item.id)) ? mailKeychainService(domain, str(item.id)) : "");

interface Preset {
  key: string;
  label: string;
  shortLabel: string;
  help: string;
  helpUrl?: { label: string; href: string };
  patch: Item;
  warn?: string;
}

// Text fields are getters so they follow the active locale.
const PRESETS: Preset[] = [
  {
    key: "gmail", label: "Gmail", shortLabel: "Gmail",
    patch: { provider: "imap", host: "imap.gmail.com", port: 993, tls: "implicit", auth: "password" },
    get help() { return pt().gmailHelp; },
    helpUrl: { get label() { return pt().gmailLink; }, href: "https://myaccount.google.com/apppasswords" },
  },
  {
    key: "qq", get label() { return pt().qq; }, shortLabel: "QQ",
    patch: { provider: "imap", host: "imap.qq.com", port: 993, tls: "implicit", auth: "password" },
    get help() { return pt().qqHelp; },
  },
  {
    key: "163", get label() { return pt().n163; }, shortLabel: "163",
    patch: { provider: "imap", host: "imap.163.com", port: 993, tls: "implicit", auth: "password" },
    get help() { return pt().n163Help; },
  },
  {
    key: "icloud", label: "iCloud", shortLabel: "iCloud",
    patch: { provider: "imap", host: "imap.mail.me.com", port: 993, tls: "implicit", auth: "password" },
    get help() { return pt().icloudHelp; },
    helpUrl: { get label() { return pt().icloudLink; }, href: "https://account.apple.com" },
  },
  {
    key: "exchange", label: "Exchange (EWS)", shortLabel: "Exchange",
    patch: { provider: "ews", auth: "ntlm" },
    get help() { return pt().exchangeHelp; },
  },
  {
    key: "outlook", label: "Outlook.com", shortLabel: "Outlook",
    patch: { provider: "imap", host: "outlook.office365.com", port: 993, tls: "implicit", auth: "xoauth2" },
    get warn() { return pt().outlookWarn; },
    get help() { return pt().outlookHelp; },
  },
];

/** Auto-detect public mail hosts when the user types an email address into an unconfigured IMAP account. */
const DOMAIN_AUTODETECT: Record<string, { presetKey?: string; host: string; label: string; auth?: string }> = {
  "gmail.com": { presetKey: "gmail", host: "imap.gmail.com", label: "Gmail" },
  "googlemail.com": { presetKey: "gmail", host: "imap.gmail.com", label: "Gmail" },
  "qq.com": { presetKey: "qq", host: "imap.qq.com", get label() { return pt().qq; } },
  "foxmail.com": { presetKey: "qq", host: "imap.qq.com", get label() { return pt().qq; } },
  "163.com": { presetKey: "163", host: "imap.163.com", get label() { return pt().n163; } },
  "126.com": { host: "imap.126.com", get label() { return pt().n126; } },
  "yeah.net": { host: "imap.yeah.net", get label() { return pt().yeah; } },
  "icloud.com": { presetKey: "icloud", host: "imap.mail.me.com", label: "iCloud" },
  "me.com": { presetKey: "icloud", host: "imap.mail.me.com", label: "iCloud" },
  "mac.com": { presetKey: "icloud", host: "imap.mail.me.com", label: "iCloud" },
  "outlook.com": { presetKey: "outlook", host: "outlook.office365.com", label: "Outlook.com", auth: "xoauth2" },
  "hotmail.com": { presetKey: "outlook", host: "outlook.office365.com", label: "Outlook.com", auth: "xoauth2" },
  "live.com": { presetKey: "outlook", host: "outlook.office365.com", label: "Outlook.com", auth: "xoauth2" },
};

const PRESET_HOSTS = new Set(PRESETS.map((p) => str(p.patch.host).toLowerCase()).filter(Boolean));
/** Default labels in every locale, so a label auto-filled under another language is still recognised as a default. */
const LOCALIZED_PRESET_LABELS = allMessages().flatMap(({ sources: { mail: { presets: p } } }) => [p.qq, p.n163, p.n126, p.yeah]);
const PRESET_LABELS = new Set(["Gmail", "iCloud", "Exchange (EWS)", "Outlook.com", ...LOCALIZED_PRESET_LABELS]);
const PRESET_SLUGS = new Set([...PRESETS.map((p) => p.key), ...[...PRESET_LABELS].map(slugKey)].filter(Boolean));

const presetOf = (item: Item): Preset | null => {
  if (str(item.provider) === "ews") return PRESETS.find((p) => p.key === "exchange")!;
  const host = str(item.host).toLowerCase();
  return host ? PRESETS.find((p) => str(p.patch.host).toLowerCase() === host) ?? null : null;
};

function secretLabel(item: Item): string {
  const s = mt().secret;
  if (str(item.provider) === "ews") return s.ews;
  if (str(item.auth) === "xoauth2") return s.oauth;
  switch (presetOf(item)?.key) {
    case "qq": case "163": return s.authCode;
    case "gmail": case "icloud": return s.appPassword;
    default: return s.generic;
  }
}

/** EWS needs `ews_url` unless a host is configured (the backend derives the endpoint from it). */
export function mailAdjustField(f: CollectorField, item: Item): CollectorField {
  if (f.key === "ews_url" && str(item.host) && !str(item.ews_url)) {
    return { ...f, required: false, help: mt().ewsDerived(str(item.host)) };
  }
  return f;
}

function ewsUrlError(raw: string): string | null {
  const t = raw.trim();
  if (!t) return null;
  try {
    const u = new URL(t);
    if (u.protocol !== "https:" || !u.hostname || u.username || u.password) {
      return mt().ewsHttpsOnly;
    }
    return null;
  } catch {
    return mt().ewsInvalid;
  }
}

/** Suggests a complete EWS URL when the user pastes just a hostname or base https origin. */
function ewsUrlSuggestion(raw: string): string | null {
  const t = raw.trim();
  if (!t || /\s/.test(t)) return null;
  if (/^[a-z0-9.-]+\.[a-z]{2,}$/i.test(t)) return `https://${t}/EWS/Exchange.asmx`;
  try {
    const u = new URL(t);
    if ((u.protocol === "https:" || u.protocol === "http:") && u.hostname && (u.pathname === "/" || u.pathname === "")) {
      return `https://${u.host}/EWS/Exchange.asmx`;
    }
  } catch { /* ignore */ }
  return null;
}

function endpointDisplay(item: Item): string {
  if (str(item.provider) === "ews") {
    const raw = str(item.ews_url);
    if (raw) {
      try { return new URL(raw).host || raw; } catch { return raw; }
    }
    return str(item.host);
  }
  const host = str(item.host);
  if (!host) return "";
  const tls = str(item.tls) || "implicit";
  const port = num(item.port, tls === "starttls" ? 143 : 993);
  const stdPort = tls === "starttls" ? 143 : 993;
  return port !== stdPort ? `${host}:${port}` : host;
}

function moreSettingsSummary(item: Item): string {
  const isEws = str(item.provider) === "ews";
  const folders = strList(item.folders);
  const includeSent = item.include_sent !== false;
  const days = num(item.lookback_days_initial, 14);
  const m = mt();
  const scopePart = folders.length > 0
    ? m.summaryFolders(folders.length)
    : includeSent ? m.summaryInboxSent : m.summaryInboxOnly;
  const connPart = isEws
    ? (str(item.auth) === "basic" ? "Basic" : "NTLM")
    : `${num(item.port, str(item.tls) === "starttls" ? 143 : 993)} · ${str(item.tls) === "starttls" ? "STARTTLS" : "SSL/TLS"}`;
  return [connPart, scopePart, m.summaryLookback(days)].join(" · ");
}

function syncChip(st: MailAccountStatus | undefined): { tone: BadgeTone; text: string; tip: string; issue?: { level: "error" | "warn"; text: string } } {
  const m = mt().status;
  const lines = [
    st?.last_ok_at && m.lastOk(formatShortTime(st.last_ok_at)),
    st?.synced_at && m.synced(formatShortTime(st.synced_at)),
    typeof st?.new_count === "number" && m.newCount(st.new_count, st?.messages_count ?? 0),
    ...(st?.errors ?? []).slice(0, 3).map((e) => m.error(e)),
    ...(st?.warnings ?? []).slice(0, 3).map((w) => m.warning(w)),
  ].filter(Boolean).join("\n");
  const a = st?.api_status ?? "";
  if (!a) return { tone: "neutral", text: m.never, tip: m.neverTip };
  if (a === "ok") {
    const warn = st?.warnings?.[0];
    return {
      tone: warn ? "warn" : "success",
      text: st?.new_count ? m.okNew(st.new_count) : m.ok,
      tip: lines,
      issue: warn ? { level: "warn", text: m.okWarn(warn) } : undefined,
    };
  }
  if (a === "partial") return { tone: "warn", text: m.partial, tip: lines, issue: { level: "warn", text: st?.errors?.[0] || st?.warnings?.[0] || m.partialIssue } };
  if (a === "auth_failed") return { tone: "danger", text: m.authFailed, tip: lines, issue: { level: "error", text: st?.errors?.[0] || m.authFailedIssue } };
  if (a === "credential_missing") return { tone: "warn", text: m.credMissing, tip: lines || m.credMissingTip, issue: { level: "warn", text: m.credMissingIssue } };
  return { tone: "danger", text: st?.stale ? m.failedStale : m.failed, tip: lines, issue: { level: "error", text: st?.errors?.[0] || m.failedIssue } };
}

/** Cleans cross-provider fields when switching between IMAP and EWS and keeps derived Keychain service / TLS port aligned. */
function applyAccountPatch(
  prev: Item,
  patch: Item,
  fields: CollectorField[],
  domainId: DomainId,
  opts?: { lockReason?: string | null; taken?: string[]; preset?: Preset | "custom" },
): Item {
  const prevProvider = str(prev.provider) || "imap";
  const nextProvider = str(patch.provider) || prevProvider;
  let out: Item = { ...prev, ...patch, provider: nextProvider };

  if (nextProvider === "ews") {
    const stalePresetHost = Boolean(str(out.ews_url)) && PRESET_HOSTS.has(str(out.host).toLowerCase());
    if (patch.host === undefined && (prevProvider !== "ews" || stalePresetHost || opts?.preset === PRESETS.find((p) => p.key === "exchange"))) {
      delete out.host;
    }
    delete out.port;
    delete out.tls;
    if (str(out.auth) !== "basic") out.auth = "ntlm";
  } else if (nextProvider === "imap") {
    delete out.ews_url;
    if (opts?.preset === "custom" && PRESET_HOSTS.has(str(prev.host).toLowerCase())) {
      out.host = "";
    }
    if (out.port === undefined || out.port === null || out.port === "") {
      out.port = str(out.tls) === "starttls" ? 143 : 993;
    }
    if (!str(out.tls)) out.tls = "implicit";
    if (prev.tls !== out.tls) {
      const port = out.port ?? 993;
      if (out.tls === "starttls" && port === 993) out.port = 143;
      else if (out.tls !== "starttls" && port === 143) out.port = 993;
    }
    if (str(out.auth) !== "xoauth2") out.auth = "password";
  }

  if (opts?.preset && opts.preset !== "custom") {
    const p = opts.preset;
    const prevLabel = str(prev.label);
    const prevId = str(prev.id);
    if (!prevLabel || PRESET_LABELS.has(prevLabel)) out.label = p.label;
    const autoId = !opts.lockReason && (!prevId || PRESET_SLUGS.has(prevId.replace(/-\d+$/, "")) || prevId === "mail" || (prevLabel && prevId === slugKey(prevLabel)));
    if (autoId) {
      const nextId = uniqueKey(p.key, opts.taken ?? [], p.key);
      out.id = nextId;
      const oldSvc = str(prev.keychain_service);
      if (!oldSvc || oldSvc.startsWith(mailKeychainService(domainId, ""))) {
        out.keychain_service = mailKeychainService(domainId, nextId);
      }
    }
  } else if (opts?.preset === "custom") {
    if (PRESET_LABELS.has(str(prev.label))) out.label = "";
  }

  const id = str(out.id);
  if (ID_RE.test(id) && !str(out.keychain_service) && !str(out.env_var)) {
    out.keychain_service = mailKeychainService(domainId, id);
  }
  return normalizeItem(out, fields);
}

interface TestState {
  busy: boolean;
  until: number;
  result: { ok: boolean; text: string; detail?: string } | null;
}

const MORE_KEYS = new Set([
  "label", "id", "port", "tls", "auth", "include_sent", "folders", "self_aliases",
  "lookback_days_initial", "max_messages_per_sync", "keychain_service", "env_var",
]);

export function MailAccountsEditor({
  field, domainId, items, savedItems, active, keychainSupported, errorKey, errorMessage, onChange, renderField, onRegisterPreSave,
}: {
  field: CollectorField;
  domainId: DomainId;
  items: Item[];
  savedItems: Item[];
  active: boolean;
  keychainSupported: boolean;
  errorKey: string | null;
  errorMessage?: string;
  onChange: (items: Item[]) => void;
  renderField: (f: CollectorField, item: Item, value: unknown, error: string | null, onChange: (v: unknown) => void) => ReactNode;
  /** Registers an async flush hook invoked right before dialog Save so typed passwords land in Keychain automatically. */
  onRegisterPreSave?: (fn: (() => Promise<boolean>) | null) => void;
}) {
  const { confirm, dialog } = useConfirm();
  const tm = useT().sources.mail;
  const fields = field.item_fields ?? [];
  const fieldByKey = useMemo(() => Object.fromEntries(fields.map((f) => [f.key, f])) as Record<string, CollectorField>, [fields]);
  const savedKeys = useMemo(() => new Set(savedItems.map((a) => str(a.id)).filter(Boolean)), [savedItems]);

  const [status, setStatus] = useState<Record<string, MailAccountStatus>>({});
  const [refreshingStatus, setRefreshingStatus] = useState(false);
  const [keychain, setKeychain] = useState<Record<string, boolean>>({});
  const [tests, setTests] = useState<Record<string, TestState>>({});
  const [draftPw, setDraftPw] = useState<Record<number, string>>({});
  const [pwBusy, setPwBusy] = useState<Record<number, boolean>>({});
  const [pwEdit, setPwEdit] = useState<Record<number, boolean>>({});
  const [pwShow, setPwShow] = useState<Record<number, boolean>>({});
  const [pwMsg, setPwMsg] = useState<Record<number, { ok: boolean; text: string } | null>>({});
  const [showHelp, setShowHelp] = useState<Record<number, boolean>>({});
  const [moreOpen, setMoreOpen] = useState<Record<number, boolean>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [autoDetectedNote, setAutoDetectedNote] = useState<Record<number, string>>({});
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  const markTouched = (index: number, key: string) =>
    setTouched((prev) => (prev[`${index}:${key}`] ? prev : { ...prev, [`${index}:${key}`]: true }));

  const serverErr = parseItemErrorKey(errorKey, field.key);
  const localErr = objectListError(field, items, active, mailAdjustField);
  const [open, setOpen] = useState<number | null>(() => (items.length === 1 && !savedKeys.size ? 0 : null));

  useEffect(() => {
    if (!serverErr) return;
    setOpen(serverErr.index);
    if (serverErr.key && MORE_KEYS.has(serverErr.key)) {
      setMoreOpen((prev) => ({ ...prev, [serverErr.index]: true }));
    }
  }, [serverErr?.index, serverErr?.key]);

  const itemsRef = useRef(items);
  itemsRef.current = items;
  const draftPwRef = useRef(draftPw);
  draftPwRef.current = draftPw;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  const loadMailStatus = useCallback(async () => {
    if (savedKeys.size === 0) { setStatus({}); return; }
    setRefreshingStatus(true);
    try {
      const res = await fetchMailStatus(domainId);
      if (res.ok) {
        const nextStatus = res.accounts ?? {};
        setStatus(nextStatus);
        const seeded: Record<string, boolean> = {};
        for (const it of itemsRef.current) {
          const id = str(it.id);
          const svc = mailServiceFor(domainId, it);
          const kc = nextStatus[id]?.keychain_configured;
          if (svc && typeof kc === "boolean") seeded[svc] = kc;
        }
        if (Object.keys(seeded).length > 0) setKeychain((prev) => ({ ...seeded, ...prev }));
      }
    } catch {
      /* new domain or no snapshot yet */
    } finally {
      setRefreshingStatus(false);
    }
  }, [domainId, savedKeys.size]);

  useEffect(() => {
    setStatus({});
    void loadMailStatus();
  }, [loadMailStatus]);

  const services = useMemo(
    () => [...new Set(items.map((it) => mailServiceFor(domainId, it)).filter(Boolean))].sort(),
    [items, domainId],
  );
  useEffect(() => {
    let cancelled = false;
    for (const svc of services) {
      if (svc in keychain) continue;
      getSourceKeychainStatus(svc)
        .then((res) => { if (!cancelled && res.ok) setKeychain((k) => ({ ...k, [svc]: res.configured })); })
        .catch(() => {});
    }
    return () => { cancelled = true; };
  }, [services.join("|")]);

  const cooling = Object.values(tests).some((t) => t.until > now);
  useEffect(() => {
    if (!cooling) return;
    const t = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(t);
  }, [cooling]);

  const saveSecretFor = useCallback(async (index: number, clear: boolean): Promise<boolean> => {
    const item = itemsRef.current[index];
    if (!item) return true;
    const svc = mailServiceFor(domainId, item);
    if (!svc) {
      setPwMsg((m) => ({ ...m, [index]: { ok: false, text: tm.needId } }));
      return false;
    }
    const rawPw = draftPwRef.current[index] ?? "";
    if (!clear && !rawPw.trim()) return true;
    if (!keychainSupported && !clear) {
      setPwMsg((m) => ({ ...m, [index]: { ok: false, text: tm.notMacos } }));
      return false;
    }
    if (clear) {
      const ok = await confirm({
        title: tm.deleteSecretTitle(secretLabel(item)),
        description: tm.deleteSecretDesc(svc),
        confirmText: tm.deleteSecretConfirm, tone: "danger",
      });
      if (!ok) return false;
    }
    setPwBusy((b) => ({ ...b, [index]: true }));
    setPwMsg((m) => ({ ...m, [index]: null }));
    try {
      if (!clear && !str(item.keychain_service)) {
        const cur = itemsRef.current;
        onChangeRef.current(cur.map((it, i) => (i === index ? { ...it, keychain_service: svc } : it)));
      }
      const res = await saveSourceKeychainToken({ keychain_service: svc, token: clear ? "" : rawPw, clear });
      setKeychain((k) => ({ ...k, [svc]: res.configured }));
      setDraftPw((d) => ({ ...d, [index]: "" }));
      setPwShow((s) => ({ ...s, [index]: false }));
      setPwEdit((e) => ({ ...e, [index]: false }));
      setPwMsg((m) => ({ ...m, [index]: { ok: true, text: clear ? tm.secretDeleted : tm.secretSaved } }));
      return true;
    } catch (e) {
      setPwMsg((m) => ({ ...m, [index]: { ok: false, text: errMsg(e, tm.secretSaveFailed) } }));
      return false;
    } finally {
      setPwBusy((b) => ({ ...b, [index]: false }));
    }
  }, [confirm, domainId, keychainSupported, tm]);

  // Flush any typed (unsaved) passwords into macOS Keychain right before the user clicks "Save changes".
  useEffect(() => {
    if (!onRegisterPreSave) return;
    const flush = async () => {
      const pending = Object.entries(draftPwRef.current).filter(([, v]) => v.trim().length > 0);
      for (const [rawIdx] of pending) {
        const idx = Number(rawIdx);
        if (!Number.isFinite(idx) || !itemsRef.current[idx]) continue;
        const ok = await saveSecretFor(idx, false);
        if (!ok) { setOpen(idx); return false; }
      }
      return true;
    };
    onRegisterPreSave(flush);
    return () => onRegisterPreSave(null);
  }, [onRegisterPreSave, saveSecretFor]);

  const takenIds = (except?: number) =>
    items.filter((_, i) => i !== except).map((it) => str(it.id)).filter(Boolean);

  const lockReasonFor = (item: Item): string | null => {
    const id = str(item.id);
    if (savedKeys.has(id)) return tm.idLocked;
    const svc = mailServiceFor(domainId, item);
    if (svc && keychain[svc] === true && str(item.keychain_service) === mailKeychainService(domainId, id)) {
      return tm.idLockedBySecret;
    }
    return null;
  };

  function updateItem(index: number, next: Item) {
    onChange(items.map((it, i) => (i === index ? next : it)));
  }

  function addAccount(preset?: Preset) {
    const taken = takenIds();
    const id = uniqueKey(preset ? preset.key : "mail", taken, preset ? preset.key : "mail");
    const base: Item = preset
      ? { id, label: preset.label, enabled: true, ...preset.patch }
      : { id, label: "", enabled: true, provider: "imap", port: 993, tls: "implicit", auth: "password" };
    const nextItem = applyAccountPatch(base, {}, fields, domainId);
    const nextIdx = items.length;
    onChange([...items, nextItem]);
    setOpen(nextIdx);
    setAddMenuOpen(false);
  }

  async function removeAccount(index: number) {
    const item = items[index];
    const name = str(item.label) || str(item.username) || str(item.id) || tm.newAccount;
    const ok = await confirm({
      title: tm.removeTitle(name),
      description: tm.removeDesc(str(item.id) ? `mail/${str(item.id)}/` : null),
      confirmText: tm.removeConfirm, tone: "danger",
    });
    if (!ok) return;
    const svc = mailServiceFor(domainId, item);
    const shared = items.some((o, i) => i !== index && mailServiceFor(domainId, o) === svc);
    if (svc && keychain[svc] === true && !shared && keychainSupported) {
      const del = await confirm({
        title: tm.removeSecretTitle,
        description: tm.removeSecretDesc(svc, isWindowsPlatform(window.zenoDesktop?.platform)),
        confirmText: tm.removeSecretConfirm, cancelText: tm.removeSecretKeep, tone: "danger",
      });
      if (del) {
        try {
          const res = await saveSourceKeychainToken({ keychain_service: svc, clear: true });
          setKeychain((k) => ({ ...k, [svc]: res.configured }));
        } catch { /* keep the account removal */ }
      }
    }
    onChange(items.filter((_, i) => i !== index));
    setOpen((o) => (o === null || o === index ? null : o > index ? o - 1 : o));
    setDraftPw({});
    setPwEdit({});
    setPwShow({});
    setPwMsg({});
    setMoreOpen({});
    setTouched({});
    setAutoDetectedNote({});
  }

  const testKey = (item: Item, index: number) => str(item.id) || `#${index}`;

  async function runTest(item: Item, index: number) {
    // Auto-store any freshly typed password into Keychain so one click on "Test connection" just works.
    if ((draftPwRef.current[index] ?? "").trim()) {
      const savedOk = await saveSecretFor(index, false);
      if (!savedOk) return;
    }
    const latest = itemsRef.current[index] ?? item;
    const k = testKey(latest, index);
    setTests((t) => ({ ...t, [k]: { busy: true, until: Date.now() + TEST_COOLDOWN_MS, result: null } }));
    setNow(Date.now());
    try {
      const res = await testMailAccount({ domain: domainId, account: latest });
      setTests((t) => ({ ...t, [k]: { ...t[k], busy: false, result: { ok: true, text: res.message || tm.testOk } } }));
    } catch (err) {
      const data = err instanceof ApiError ? (err.data as MailTestResult | null) : null;
      const until = data?.code === "rate_limited" && data.retry_after
        ? Date.now() + data.retry_after * 1000
        : Date.now() + TEST_COOLDOWN_MS;
      const reachedServer = data?.code !== "invalid" && data?.code !== "credential_missing";
      setTests((t) => ({
        ...t,
        [k]: {
          busy: false,
          until: reachedServer ? until : 0,
          result: { ok: false, text: errMsg(err, tm.testFailed), detail: data?.detail },
        },
      }));
    }
  }

  function clearTestResult(item: Item, index: number) {
    const k = testKey(item, index);
    setTests((t) => (t[k] ? { ...t, [k]: { ...t[k], result: null } } : t));
  }

  const errFor = (index: number, key: string): string | null => {
    const item = items[index];
    const isTouched = Boolean(touched[`${index}:${key}`]) || savedKeys.has(str(item.id));
    if (serverErr && serverErr.index === index) {
      const mapped = str(item.provider) === "ews" && serverErr.key === "host" ? "ews_url" : serverErr.key;
      if (mapped === key || (!mapped && key === "id")) return errorMessage || tm.invalid;
    }
    if (key === "ews_url" && str(item.provider) === "ews") {
      const raw = str(item.ews_url);
      if (raw && (isTouched || !"https://".startsWith(raw.toLowerCase()))) {
        const urlErr = ewsUrlError(raw);
        if (urlErr) return urlErr;
      }
    }
    if (localErr && localErr.index === index && localErr.key === key) {
      if (key === "id") return Boolean(str(item.id)) || isTouched ? localErr.message : null;
      return isTouched ? localErr.message : null;
    }
    return null;
  };

  const renderSchemaField = (index: number, item: Item, key: string, spanFull = false) => {
    const raw = fieldByKey[key];
    if (!raw) return null;
    const f = mailAdjustField(raw, item);
    return (
      <div key={f.key} className={spanFull || f.type === "string_list" ? "md:col-span-2" : ""}>
        {renderField(f, item, item[f.key], errFor(index, f.key), (v) =>
          updateItem(index, applyAccountPatch(item, { [f.key]: v }, fields, domainId)),
        )}
      </div>
    );
  };

  if (items.length === 0) {
    return (
      <div>
        {dialog}
        <div className="space-y-3 rounded-xl border border-stone-200/90 bg-white px-4 py-4">
          <div className="text-xs text-stone-600">
            <span className="font-semibold text-stone-800">{tm.pickTitle}</span>
            <span className="ml-1.5 text-stone-400">{tm.pickHint}</span>
          </div>
          <div className="flex flex-wrap gap-2">
            {PRESETS.map((p) => (
              <Button key={p.key} variant="secondary" size="sm" onClick={() => addAccount(p)}>
                <Mail className="h-3.5 w-3.5 text-stone-400" />
                {p.label}
                {p.warn && <span className="rounded bg-amber-100 px-1.5 py-0.5 text-xs font-medium leading-4 text-amber-700">{p.warn}</span>}
              </Button>
            ))}
            <Button variant="secondary" size="sm" onClick={() => addAccount()} className="border-dashed">
              <Server className="h-3.5 w-3.5 text-stone-400" />{tm.otherImap}
            </Button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="space-y-2.5">
      {dialog}
      {items.map((item, index) => {
        const key = str(item.id);
        const label = str(item.label);
        const isEws = str(item.provider) === "ews";
        const isOpen = open === index;
        const itemOn = item.enabled !== false;
        const saved = savedKeys.has(key);
        const svc = mailServiceFor(domainId, item);
        const envVar = str(item.env_var);
        const kcState = svc ? keychain[svc] : undefined;
        const st = saved ? status[key] : undefined;
        const chip = saved ? syncChip(st) : null;
        const lockReason = lockReasonFor(item);
        const curPreset = presetOf(item);
        const test = tests[testKey(item, index)];
        const wait = test ? Math.ceil((test.until - now) / 1000) : 0;

        const allKeys = ["id", "label", "username", "ews_url", "host", "port", "tls", "auth", "include_sent", "folders", "self_aliases", "lookback_days_initial", "max_messages_per_sync", "keychain_service", "env_var"];
        const rowErr = (serverErr?.index === index) || allKeys.some((fk) => Boolean(errFor(index, fk)));
        const hasMoreErr = [...MORE_KEYS].some((fk) => Boolean(errFor(index, fk)));
        const isMoreOpen = Boolean(moreOpen[index]) || hasMoreErr;

        const typedPw = draftPw[index] ?? "";
        const missingCred = !envVar && kcState === false && !typedPw.trim();
        const dotError = active && itemOn && (rowErr || chip?.tone === "danger");
        const dotWarn = active && itemOn && !dotError && (missingCred || chip?.tone === "warn");
        const dotOk = active && itemOn && !dotError && !dotWarn;

        const hostDisplay = endpointDisplay(item);
        const titleText = label || str(item.username) || key || tm.newMailAccount;
        const syncMeta = st?.last_ok_at || st?.synced_at
          ? `${typeof st.messages_count === "number" ? tm.snapshotCount(st.messages_count) : ""}${formatShortTime(st.last_ok_at || st.synced_at)}`
          : null;
        const subtitleParts = [
          str(item.username) && str(item.username) !== titleText ? str(item.username) : "",
          hostDisplay,
          syncMeta,
        ].filter(Boolean);

        const ewsSuggest = isEws ? ewsUrlSuggestion(rawStr(item.ews_url)) : null;

        const handleUsernameChange = (nextVal: string) => {
          let patch: Item = { username: nextVal };
          // Auto-detect well-known public mail domains when host isn't set yet on IMAP.
          if (!isEws && !str(item.host)) {
            const at = nextVal.trim().toLowerCase().lastIndexOf("@");
            const dom = at > 0 ? nextVal.trim().toLowerCase().slice(at + 1) : "";
            const hit = dom ? DOMAIN_AUTODETECT[dom] : undefined;
            if (hit) {
              patch = {
                ...patch,
                provider: "imap",
                host: hit.host,
                port: 993,
                tls: "implicit",
                auth: hit.auth ?? "password",
                ...(!str(item.label) || PRESET_LABELS.has(str(item.label)) ? { label: hit.label } : {}),
              };
              setAutoDetectedNote((n) => ({ ...n, [index]: tm.autoDetected(hit.label, hit.host) }));
            }
          }
          updateItem(index, applyAccountPatch(item, patch, fields, domainId));
        };

        const changeId = (nextId: string) => {
          const oldSvc = str(item.keychain_service);
          const derived = oldSvc === "" || oldSvc.startsWith(mailKeychainService(domainId, ""));
          const patch: Item = { id: nextId };
          if (derived && ID_RE.test(nextId)) patch.keychain_service = mailKeychainService(domainId, nextId);
          updateItem(index, applyAccountPatch(item, patch, fields, domainId));
        };

        const testBtnTooltip = wait > 0 && !test?.busy
          ? tm.rateWait(tm.rateHint, wait)
          : tm.testTip(isEws);

        const helpVisible = Boolean(curPreset && (curPreset.warn || showHelp[index]));

        return (
          <div
            key={index}
            data-object-item={index}
            className={`overflow-hidden rounded-xl border bg-white transition-colors ${
              rowErr ? "border-rose-300 ring-2 ring-rose-100" : isOpen ? "border-stone-300/90 shadow-2xs" : "border-stone-200/90 hover:border-stone-300/80"
            }`}
          >
            {/* Compact 2-line Account Header */}
            <div className="flex items-start justify-between gap-3 px-3.5 py-2.5">
              <button
                type="button"
                onClick={() => setOpen(isOpen ? null : index)}
                aria-expanded={isOpen}
                className="min-w-0 flex-1 text-left"
              >
                <div className="flex items-center gap-2">
                  {isOpen ? <ChevronDown className="h-3.5 w-3.5 shrink-0 text-stone-400" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0 text-stone-400" />}
                  <StatusDot ok={dotOk} warn={dotWarn} error={dotError} />
                  <span className="truncate text-sm font-semibold text-stone-900">{titleText}</span>
                  <span className="shrink-0 rounded-md bg-stone-100 px-1.5 py-0.5 font-mono text-xs font-medium leading-4 text-stone-500">
                    {isEws ? "EWS" : "IMAP"}
                  </span>
                  {!saved && <Badge tone="indigo">{tm.isNew}</Badge>}
                </div>
                <div className="mt-0.5 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 pl-[22px] text-xs text-stone-500">
                  {subtitleParts.length > 0 ? (
                    subtitleParts.map((part, pi) => (
                      <span key={pi} className="inline-flex min-w-0 items-center gap-1.5">
                        {pi > 0 && <span className="text-stone-300">·</span>}
                        <span className={`truncate ${pi <= 1 ? "font-mono text-stone-500" : "text-stone-400"}`}>{part}</span>
                      </span>
                    ))
                  ) : (
                    <span className="text-stone-400">{tm.fillToEnable}</span>
                  )}
                </div>
              </button>

              {/* Right-aligned Status & Controls (quick Test shown when collapsed; inside form when expanded) */}
              <div className="flex shrink-0 items-center gap-1.5 pt-0.5">
                {envVar ? (
                  <Tooltip content={tm.envTip(envVar)}>
                    <span><Badge tone="neutral"><KeyRound className="h-3 w-3" />{tm.envBadge}</Badge></span>
                  </Tooltip>
                ) : missingCred ? (
                  <Badge tone="warn"><KeyRound className="h-3 w-3" />{tm.noPassword}</Badge>
                ) : null}

                {saved && chip && !(missingCred && st?.api_status === "credential_missing") && (
                  <Tooltip content={chip.tip}>
                    <span><Badge tone={chip.tone}>{chip.text}</Badge></span>
                  </Tooltip>
                )}

                {!isOpen && (
                  <Tooltip content={testBtnTooltip}>
                    <span className="inline-flex">
                      <Button variant="ghost" size="xs" disabled={test?.busy || wait > 0} onClick={() => void runTest(item, index)}>
                        <PlugZap className={`h-3 w-3 ${test?.busy ? "animate-pulse" : ""}`} />
                        {test?.busy ? tm.testingShort : wait > 0 ? `${wait}s` : tm.test}
                      </Button>
                    </span>
                  </Tooltip>
                )}
                <Switch checked={itemOn} onCheckedChange={(v) => updateItem(index, applyAccountPatch(item, { enabled: v }, fields, domainId))} aria-label={tm.toggleAria(itemOn, titleText)} />
                <Tooltip content={tm.removeTip}>
                  <Button variant="danger-ghost" size="icon-xs" onClick={() => void removeAccount(index)} aria-label={tm.removeAria(titleText)}>
                    <Trash2 className="h-3.5 w-3.5" />
                  </Button>
                </Tooltip>
              </div>
            </div>

            {/* Always-visible Test Result OR Sync Issue Strip */}
            {test?.result ? (
              <div className={`flex items-start gap-2 border-t px-3.5 py-2 text-xs ${test.result.ok ? "border-emerald-100 bg-emerald-50/75 text-emerald-800" : "border-rose-100 bg-rose-50/75 text-rose-700"}`}>
                {test.result.ok ? <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-600" /> : <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-600" />}
                <div className="min-w-0 flex-1">
                  <div className="font-medium break-words">{test.result.text}</div>
                  {test.result.detail && <div className="mt-0.5 font-mono text-2xs break-all opacity-80">{test.result.detail}</div>}
                </div>
                <button type="button" onClick={() => clearTestResult(item, index)} aria-label={tm.closeResult} className="shrink-0 rounded p-0.5 opacity-60 transition hover:bg-black/5 hover:opacity-100">
                  <X className="h-3 w-3" />
                </button>
              </div>
            ) : saved && active && itemOn && chip?.issue ? (
              <div className={`flex items-start gap-2 border-t px-3.5 py-1.5 text-xs ${chip.issue.level === "error" ? "border-rose-100 bg-rose-50/60 text-rose-700" : "border-amber-100 bg-amber-50/60 text-amber-800"}`}>
                <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                <span className="min-w-0 flex-1 truncate" title={chip.issue.text}>{chip.issue.text}</span>
              </div>
            ) : null}

            {/* Minimal Expanded Form: only 2–3 fields + 1 collapsed "More settings" */}
            {isOpen && (
              <div className={`space-y-3 border-t border-stone-100 bg-white px-4 py-3.5 ${active && itemOn ? "" : "opacity-70"}`}>
                {/* Compact 1-row Provider Switcher */}
                <div className="flex flex-wrap items-center gap-1">
                  {PRESETS.map((p) => {
                    const selected = curPreset?.key === p.key;
                    return (
                      <button
                        key={p.key}
                        type="button"
                        onClick={() => {
                          setAutoDetectedNote((n) => ({ ...n, [index]: "" }));
                          updateItem(index, applyAccountPatch(item, p.patch, fields, domainId, { lockReason, taken: takenIds(index), preset: p }));
                        }}
                        className={`inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium transition ${
                          selected
                            ? "border-stone-900 bg-stone-900 text-white"
                            : "border-stone-200/90 bg-white text-stone-600 hover:border-stone-300 hover:text-stone-900"
                        }`}
                      >
                        {p.shortLabel}
                        {p.warn && (
                          <span className={`rounded px-1.5 py-0.5 text-xs leading-4 ${selected ? "bg-white/20 text-white" : "bg-amber-100 text-amber-700"}`}>
                            OAuth
                          </span>
                        )}
                      </button>
                    );
                  })}
                  <button
                    type="button"
                    onClick={() => {
                      setAutoDetectedNote((n) => ({ ...n, [index]: "" }));
                      updateItem(index, applyAccountPatch(item, { provider: "imap", port: 993, tls: "implicit", auth: "password" }, fields, domainId, { lockReason, taken: takenIds(index), preset: "custom" }));
                    }}
                    className={`inline-flex items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium transition ${
                      !curPreset
                        ? "border-stone-900 bg-stone-900 text-white"
                        : "border-stone-200/90 bg-white text-stone-600 hover:border-stone-300 hover:text-stone-900"
                    }`}
                  >
                    {tm.otherImap}
                  </button>
                </div>

                {/* Core Fields: ONLY what's strictly needed (2 fields for known IMAP, 3 for Exchange/custom IMAP) */}
                <div className="space-y-3">
                  {/* 1. Login / Email */}
                  <MailTextInput
                    label={isEws ? tm.loginAccount : tm.emailAddress}
                    required
                    value={rawStr(item.username)}
                    placeholder={isEws ? tm.ewsUserPlaceholder : "you@example.com"}
                    error={errFor(index, "username")}
                    mono
                    onBlur={() => markTouched(index, "username")}
                    onChange={handleUsernameChange}
                    extra={autoDetectedNote[index] ? <div className="mt-1 text-2xs text-emerald-700">{autoDetectedNote[index]}</div> : null}
                  />

                  {/* 2. Server Address (ONLY shown for Exchange EWS or custom IMAP; hidden for Gmail/QQ/163/iCloud/Outlook!) */}
                  {isEws ? (
                    <MailTextInput
                      label={tm.ewsUrl}
                      required={mailAdjustField(fieldByKey.ews_url ?? { key: "ews_url", type: "string", label: tm.ewsUrl, required: true }, item).required}
                      value={rawStr(item.ews_url)}
                      placeholder="https://webmail.company.com/ews/exchange.asmx"
                      error={errFor(index, "ews_url")}
                      mono
                      onBlur={() => markTouched(index, "ews_url")}
                      onChange={(v) => updateItem(index, applyAccountPatch(item, { ews_url: v }, fields, domainId))}
                      extra={ewsSuggest ? (
                        <button
                          type="button"
                          onClick={() => updateItem(index, applyAccountPatch(item, { ews_url: ewsSuggest }, fields, domainId))}
                          className="mt-1 inline-flex items-center gap-1 rounded bg-indigo-50 px-1.5 py-0.5 font-mono text-2xs text-indigo-700 transition hover:bg-indigo-100"
                        >
                          {tm.completeTo(ewsSuggest)}
                        </button>
                      ) : null}
                    />
                  ) : !curPreset ? (
                    <MailTextInput
                      label={tm.imapHost}
                      required
                      value={rawStr(item.host)}
                      placeholder="imap.example.com"
                      error={errFor(index, "host")}
                      mono
                      onBlur={() => markTouched(index, "host")}
                      onChange={(v) => updateItem(index, applyAccountPatch(item, { host: v }, fields, domainId))}
                    />
                  ) : null}

                  {/* 3. Password / Auth Code (inline, lightweight, auto-saved on Test or Save!) */}
                  <div className="min-w-0">
                    <div className="mb-1 flex flex-wrap items-center justify-between gap-2 text-xs">
                      <span className="flex items-center gap-1 font-medium text-stone-600">
                        <span>{secretLabel(item)}</span>
                        <Tooltip content={tm.keychainOnlyTip(svc)}>
                          <span tabIndex={0} className="inline-flex cursor-help text-stone-400"><Lock className="h-3 w-3" /></span>
                        </Tooltip>
                      </span>
                      {curPreset && !curPreset.warn && (
                        <button
                          type="button"
                          onClick={() => setShowHelp((h) => ({ ...h, [index]: !h[index] }))}
                          className="inline-flex items-center gap-1 text-2xs text-stone-400 transition hover:text-stone-700"
                        >
                          <HelpCircle className="h-3 w-3" />{showHelp[index] ? tm.hideHelp : tm.howToGet}
                        </button>
                      )}
                    </div>

                    {helpVisible && curPreset && (
                      <div className={`mb-2 flex flex-wrap items-start justify-between gap-2 rounded-lg px-2.5 py-1.5 text-xs leading-relaxed ${
                        curPreset.warn ? "bg-amber-50 text-amber-800 ring-1 ring-amber-200/80" : "bg-stone-100/80 text-stone-600"
                      }`}>
                        <span className="min-w-0 flex-1">{curPreset.help}</span>
                        {curPreset.helpUrl && (
                          <a href={curPreset.helpUrl.href} target="_blank" rel="noreferrer" className="inline-flex shrink-0 items-center gap-0.5 font-medium text-indigo-600 hover:underline">
                            {curPreset.helpUrl.label}<ExternalLink className="h-3 w-3" />
                          </a>
                        )}
                      </div>
                    )}

                    {envVar && kcState !== true && !pwEdit[index] ? (
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-stone-200/80 bg-white px-2.5 py-1.5 text-xs text-stone-600">
                        <span>{tm.usingEnv(<code className="rounded bg-stone-100 px-1 py-0.5 font-mono text-stone-800">{envVar}</code>)}</span>
                        {keychainSupported && (
                          <button type="button" onClick={() => setPwEdit((e) => ({ ...e, [index]: true }))} className="text-stone-400 transition hover:text-stone-800 hover:underline">
                            {tm.switchToKeychain}
                          </button>
                        )}
                      </div>
                    ) : !keychainSupported ? (
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-200/80 bg-amber-50/70 px-2.5 py-1.5 text-xs text-amber-800">
                        <span>{tm.nonMacosEnv(<code className="font-mono">env_var</code>)}</span>
                        <button type="button" onClick={() => setMoreOpen((m) => ({ ...m, [index]: true }))} className="font-medium underline">{tm.goFill}</button>
                      </div>
                    ) : kcState === true && !pwEdit[index] ? (
                      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-emerald-200/80 bg-emerald-50/50 px-3 py-1.5">
                        <span className="flex items-center gap-1.5 text-xs font-medium text-emerald-800">
                          <Check className="h-3.5 w-3.5 text-emerald-600" />{tm.inKeychain}
                        </span>
                        <span className="flex items-center gap-1">
                          <Button variant="ghost" size="xs" onClick={() => setPwEdit((e) => ({ ...e, [index]: true }))}>{tm.replace}</Button>
                          <Button variant="ghost" size="xs" disabled={pwBusy[index]} onClick={() => void saveSecretFor(index, true)}>{tm.delete}</Button>
                        </span>
                      </div>
                    ) : (
                      <form
                        className="flex items-center gap-1.5"
                        onSubmit={(e) => { e.preventDefault(); if (typedPw.trim()) void saveSecretFor(index, false); }}
                      >
                        <div className="relative min-w-0 flex-1">
                          <Input
                            size="sm"
                            type={pwShow[index] ? "text" : "password"}
                            autoComplete="new-password"
                            value={typedPw}
                            onChange={(e) => {
                              setDraftPw((d) => ({ ...d, [index]: e.target.value }));
                              if (pwMsg[index]) setPwMsg((m) => ({ ...m, [index]: null }));
                            }}
                            placeholder={tm.pastePlaceholder(secretLabel(item))}
                            aria-label={tm.secretAria(secretLabel(item))}
                            className="bg-white pr-8"
                          />
                          <button
                            type="button"
                            onClick={() => setPwShow((s) => ({ ...s, [index]: !s[index] }))}
                            aria-label={pwShow[index] ? tm.hidePassword : tm.showPassword}
                            className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-0.5 text-stone-400 transition hover:text-stone-700"
                          >
                            {pwShow[index] ? <EyeOff className="h-3.5 w-3.5" /> : <Eye className="h-3.5 w-3.5" />}
                          </button>
                        </div>
                        {typedPw.trim() && (
                          <Button type="submit" variant="soft" size="sm" disabled={pwBusy[index]}>
                            {pwBusy[index] ? tm.storing : tm.storeNow}
                          </Button>
                        )}
                        {pwEdit[index] && (
                          <Button variant="ghost" size="sm" onClick={() => { setPwEdit((e) => ({ ...e, [index]: false })); setDraftPw((d) => ({ ...d, [index]: "" })); setPwShow((s) => ({ ...s, [index]: false })); }}>
                            {tm.cancel}
                          </Button>
                        )}
                      </form>
                    )}

                    {pwMsg[index] && (
                      <div className={`mt-1 text-2xs ${pwMsg[index]!.ok ? "text-emerald-700" : "text-rose-600"}`}>{pwMsg[index]!.text}</div>
                    )}
                  </div>
                </div>

                {/* Action Row: Single "More settings" toggle on left, "Test connection" on right */}
                <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                  <button
                    type="button"
                    onClick={() => setMoreOpen((m) => ({ ...m, [index]: !isMoreOpen }))}
                    aria-expanded={isMoreOpen}
                    className="inline-flex min-w-0 items-center gap-1.5 rounded-md py-1 text-xs text-stone-500 transition hover:text-stone-900"
                  >
                    <SlidersHorizontal className="h-3 w-3 shrink-0 text-stone-400" />
                    <span className="font-medium">{tm.moreSettings}</span>
                    {!isMoreOpen && <span className="truncate text-2xs text-stone-400">· {moreSettingsSummary(item)}</span>}
                    {isMoreOpen ? <ChevronDown className="h-3 w-3 shrink-0 text-stone-400" /> : <ChevronRight className="h-3 w-3 shrink-0 text-stone-400" />}
                  </button>

                  <div className="flex shrink-0 items-center gap-1.5">
                    {saved && (
                      <Tooltip content={tm.refreshStatusTip}>
                        <Button variant="ghost" size="icon-xs" disabled={refreshingStatus} onClick={() => void loadMailStatus()} aria-label={tm.refreshStatusAria}>
                          <RefreshCw className={`h-3 w-3 ${refreshingStatus ? "animate-spin" : ""}`} />
                        </Button>
                      </Tooltip>
                    )}
                    <Tooltip content={testBtnTooltip}>
                      <span className="inline-flex">
                        <Button variant="secondary" size="sm" disabled={test?.busy || wait > 0 || pwBusy[index]} onClick={() => void runTest(item, index)}>
                          <PlugZap className={`h-3.5 w-3.5 ${test?.busy ? "animate-pulse" : ""}`} />
                          {test?.busy ? tm.testing : wait > 0 ? `${wait}s` : tm.testConnection}
                        </Button>
                      </span>
                    </Tooltip>
                  </div>
                </div>

                {/* Unified Collapsible "More settings" Section — flat divider instead of another nested card */}
                {isMoreOpen && (
                  <div className="space-y-4 border-t border-stone-100 pt-3.5">
                    {/* Name & ID */}
                    <div className="space-y-2.5">
                      <div className="text-2xs font-semibold tracking-wide text-stone-400">{tm.groupIdentity}</div>
                      <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                        <MailTextInput
                          label={tm.displayName}
                          value={rawStr(item.label)}
                          placeholder={isEws ? tm.companyMail : curPreset?.label ?? tm.workMail}
                          error={errFor(index, "label")}
                          onChange={(v) => updateItem(index, applyAccountPatch(item, { label: v }, fields, domainId))}
                        />
                        <AccountIdField
                          field={fieldByKey.id}
                          value={key}
                          lockReason={lockReason}
                          error={errFor(index, "id")}
                          onBlur={() => markTouched(index, "id")}
                          onChange={changeId}
                        />
                      </div>
                    </div>

                    {/* Connection details */}
                    <div className="space-y-2.5 border-t border-stone-100 pt-3">
                      <div className="text-2xs font-semibold tracking-wide text-stone-400">{tm.groupConnection}</div>
                      {isEws ? (
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div>
                            <div className="text-xs font-medium text-stone-700">{tm.authMethod}</div>
                            <div className="text-2xs text-stone-400">
                              {str(item.auth) === "basic" ? tm.authBasicHint : tm.authNtlmHint}
                            </div>
                          </div>
                          <SegmentedControl
                            value={str(item.auth) === "basic" ? "basic" : "ntlm"}
                            onChange={(v) => updateItem(index, applyAccountPatch(item, { auth: v }, fields, domainId))}
                            options={[
                              { value: "ntlm", label: tm.ntlmRecommended },
                              { value: "basic", label: "Basic" },
                            ]}
                          />
                        </div>
                      ) : (
                        <div className="space-y-3">
                          <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
                            <div className="md:col-span-8">
                              <MailTextInput
                                label={tm.imapHost}
                                required
                                value={rawStr(item.host)}
                                placeholder="imap.example.com"
                                error={errFor(index, "host")}
                                mono
                                onBlur={() => markTouched(index, "host")}
                                onChange={(v) => updateItem(index, applyAccountPatch(item, { host: v }, fields, domainId))}
                              />
                            </div>
                            <div className="md:col-span-4">
                              <MailPortInput
                                value={item.port}
                                placeholder={str(item.tls) === "starttls" ? "143" : "993"}
                                error={errFor(index, "port")}
                                onChange={(v) => updateItem(index, applyAccountPatch(item, { port: v }, fields, domainId))}
                              />
                            </div>
                          </div>
                          <div className="flex flex-wrap items-center justify-between gap-3">
                            <div className="flex items-center gap-2">
                              <span className="text-xs text-stone-600">{tm.encryption}</span>
                              <SegmentedControl
                                value={str(item.tls) === "starttls" ? "starttls" : "implicit"}
                                onChange={(v) => updateItem(index, applyAccountPatch(item, { tls: v }, fields, domainId))}
                                options={[{ value: "implicit", label: "SSL/TLS" }, { value: "starttls", label: "STARTTLS" }]}
                              />
                            </div>
                            <div className="flex items-center gap-2">
                              <span className="text-xs text-stone-600">{tm.auth}</span>
                              <SegmentedControl
                                value={str(item.auth) === "xoauth2" ? "xoauth2" : "password"}
                                onChange={(v) => updateItem(index, applyAccountPatch(item, { auth: v }, fields, domainId))}
                                options={[{ value: "password", label: tm.passwordOrCode }, { value: "xoauth2", label: "XOAUTH2" }]}
                              />
                            </div>
                          </div>
                        </div>
                      )}
                    </div>

                    {/* Scope */}
                    <div className="space-y-2.5 border-t border-stone-100 pt-3">
                      <div className="text-2xs font-semibold tracking-wide text-stone-400">{tm.groupScope}</div>
                      <div className="grid grid-cols-1 gap-x-4 gap-y-3 md:grid-cols-2">
                        {renderSchemaField(index, item, "include_sent", true)}
                        {renderSchemaField(index, item, "folders", true)}
                        {renderSchemaField(index, item, "self_aliases", true)}
                      </div>
                      {st?.folders && st.folders.length > 0 && (
                        <div className="flex flex-wrap items-center gap-1.5 text-2xs text-stone-400">
                          <Folder className="h-3 w-3" />
                          <span>{tm.recentFolders}</span>
                          {st.folders.map((f) => (
                            <span key={f.name} className="rounded bg-stone-100 px-1.5 py-0.5 font-mono text-stone-600">
                              {f.name}{f.is_sent ? tm.sentSuffix : ""}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>

                    {/* Advanced */}
                    <div className="space-y-2.5 border-t border-stone-100 pt-3">
                      <div className="text-2xs font-semibold tracking-wide text-stone-400">{tm.groupLimits}</div>
                      <div className="grid grid-cols-1 gap-x-4 gap-y-3 md:grid-cols-2">
                        {renderSchemaField(index, item, "lookback_days_initial")}
                        {renderSchemaField(index, item, "max_messages_per_sync")}
                        {renderSchemaField(index, item, "keychain_service")}
                        {renderSchemaField(index, item, "env_var")}
                      </div>
                    </div>
                  </div>
                )}

                {serverErr?.index === index && serverErr.key && !fieldByKey[serverErr.key] && !(isEws && serverErr.key === "host") && (
                  <FieldError message={errorMessage} />
                )}
              </div>
            )}
          </div>
        );
      })}

      {/* Add Another Account Popover */}
      <Popover open={addMenuOpen} onOpenChange={setAddMenuOpen}>
        <PopoverTrigger asChild>
          <button
            type="button"
            className="flex w-full items-center justify-center gap-1.5 rounded-xl border border-dashed border-stone-300/90 bg-white/60 py-2 text-xs font-medium text-stone-500 transition hover:border-stone-400 hover:bg-white hover:text-stone-900"
          >
            <Plus className="h-3.5 w-3.5" />{tm.addAccount}
          </button>
        </PopoverTrigger>
        <PopoverContent align="center" className="w-56 p-1.5">
          <div className="px-2.5 py-1 text-2xs font-medium text-stone-400">{tm.pickType}</div>
          <div className="space-y-0.5">
            {PRESETS.map((p) => (
              <button
                key={p.key}
                type="button"
                onClick={() => addAccount(p)}
                className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950"
              >
                <span>{p.label}</span>
                {p.warn && <span className="shrink-0 rounded bg-amber-100 px-1.5 py-0.5 text-xs font-medium leading-4 text-amber-700">{p.warn}</span>}
              </button>
            ))}
            <div className="my-1 border-t border-stone-100" />
            <button
              type="button"
              onClick={() => addAccount()}
              className="flex w-full items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-xs font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950"
            >
              <Server className="h-3.5 w-3.5 text-stone-400" />
              <span>{tm.otherImap}</span>
            </button>
          </div>
        </PopoverContent>
      </Popover>
    </div>
  );
}

function MailTextInput({ label, required, value, placeholder, error, mono, onBlur, onChange, extra }: {
  label: string; required?: boolean; value: string; placeholder?: string;
  error: string | null; mono?: boolean; onBlur?: () => void; onChange: (v: string) => void; extra?: ReactNode;
}) {
  const id = useId();
  return (
    <div className="min-w-0">
      <div className="mb-1 flex items-center gap-1 text-xs font-medium text-stone-600">
        <label htmlFor={id}>{label}{required && <span className="ml-0.5 text-rose-500" aria-hidden>*</span>}</label>
      </div>
      <Input
        id={id} size="sm" value={value} error={Boolean(error)} aria-invalid={Boolean(error) || undefined}
        placeholder={placeholder} onBlur={onBlur} onChange={(e) => onChange(e.target.value)}
        className={`bg-white ${mono ? "font-mono" : ""}`}
      />
      {extra}
      <FieldError message={error} className="mt-1" />
    </div>
  );
}

function MailPortInput({ value, placeholder, error, onChange }: {
  value: unknown; placeholder: string; error: string | null; onChange: (v: unknown) => void;
}) {
  const id = useId();
  const tm = useT().sources.mail;
  return (
    <div className="min-w-0">
      <div className="mb-1 text-xs font-medium text-stone-600"><label htmlFor={id}>{tm.port}</label></div>
      <Input
        id={id} size="sm" type="number" inputMode="numeric" step={1}
        value={typeof value === "number" ? String(value) : typeof value === "string" ? value : ""}
        placeholder={placeholder} error={Boolean(error)} aria-invalid={Boolean(error) || undefined}
        onChange={(e) => {
          const r = e.target.value.trim();
          if (!r) onChange(undefined);
          else { const n = Number(r); onChange(Number.isFinite(n) ? Math.trunc(n) : r); }
        }}
        className="bg-white font-mono"
      />
      <FieldError message={error} className="mt-1" />
    </div>
  );
}

function AccountIdField({ field, value, lockReason, error, onBlur, onChange }: {
  field?: CollectorField; value: string; lockReason: string | null; error: string | null; onBlur?: () => void; onChange: (v: string) => void;
}) {
  const id = useId();
  const tm = useT().sources.mail;
  const help = field?.help ?? tm.idHelp;
  return (
    <div className="min-w-0">
      <div className="mb-1 flex items-center gap-1 text-xs font-medium text-stone-600">
        <label htmlFor={id}>{field?.label ?? tm.accountId}<span className="ml-0.5 text-rose-500" aria-hidden>*</span></label>
        <Tooltip content={help}>
          <span tabIndex={0} role="note" aria-label={help} className="inline-flex">
            <Info className="h-3 w-3 text-stone-400" aria-hidden />
          </span>
        </Tooltip>
      </div>
      <div className="relative">
        <Input
          id={id} size="sm" value={value} readOnly={Boolean(lockReason)} error={Boolean(error)} aria-invalid={Boolean(error) || undefined}
          placeholder={field?.placeholder ?? "work"}
          onBlur={onBlur}
          onChange={(e) => onChange(e.target.value.toLowerCase())}
          className={`font-mono ${lockReason ? "bg-stone-100/70 pr-8 text-stone-500 focus:ring-0" : "bg-white"}`}
        />
        {lockReason && (
          <Tooltip content={lockReason}>
            <span tabIndex={0} aria-label={lockReason} className="absolute top-1/2 right-2 inline-flex -translate-y-1/2 text-stone-400">
              <Lock className="h-3 w-3" />
            </span>
          </Tooltip>
        )}
      </div>
      <FieldError message={error} className="mt-1" />
    </div>
  );
}

/** Keychain items that the given accounts point to and that exist (for the collector-removal confirmation). */
export async function configuredMailKeychainItems(domain: DomainId, accounts: Item[]): Promise<Array<{ name: string; service: string }>> {
  const list = accounts.map((a) => ({ name: str(a.label) || str(a.username) || str(a.id), service: mailServiceFor(domain, a) })).filter((x) => x.service);
  const uniq = list.filter((x, i) => list.findIndex((y) => y.service === x.service) === i);
  const checked = await Promise.all(uniq.map(async (x) => {
    try { return (await getSourceKeychainStatus(x.service)).configured ? x : null; } catch { return null; }
  }));
  return checked.filter((x): x is { name: string; service: string } => x !== null);
}
