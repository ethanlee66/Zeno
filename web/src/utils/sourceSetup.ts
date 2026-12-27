import { discoverSources, fetchConfig, getSourceKeychainStatus, type SourceDiscovery } from "../api";
import { mailKeychainService } from "../components/sources/MailAccountsEditor";
import { domainsConfigChanged } from "../configBus";
import { unwrapToolCall } from "../legacy";
import type { ChatToolRecord, ConfigResponse, DomainId } from "../types";

export { mailKeychainService };

export const SETUP_CARD_KINDS: ReadonlySet<string> = new Set([
  "feishu", "wecom", "github", "cnb", "gitlab", "dingtalk", "mail", "slack",
]);

/** Collectors that only depend on Keychain / env secrets and never need local CLI or Git probing. */
const KEYCHAIN_ONLY_KINDS: ReadonlySet<string> = new Set(["mail", "dingtalk", "slack"]);

export interface ConfiguredSourceTarget {
  domain: DomainId;
  kind: string;
}

export interface MailAcctView {
  id: string;
  label: string;
  username: string;
  keychain_service: string;
  env_var: string;
  enabled: boolean;
}

/** True when an MCP or Fast Brain tool result payload explicitly reported `{"ok": false, ...}`. */
export const isToolResultFailed = (summary?: string): boolean =>
  Boolean(summary && /"ok"\s*:\s*false\b/.test(summary));

/** Mirrors `sources::collector_keychain_service`: `zeno-<domain ≤ 24>-<kind>-token|secret`. */
export function collectorKeychainService(domain: string, kind: string): string {
  const dom = domain.trim().slice(0, 24).replace(/-+$/, "");
  if (!dom) return "";
  switch (kind) {
    case "github": return `zeno-${dom}-github-token`;
    case "gitlab": return `zeno-${dom}-gitlab-token`;
    case "cnb": return `zeno-${dom}-cnb-token`;
    case "dingtalk": return `zeno-${dom}-dingtalk-secret`;
    case "wecom": return `zeno-${dom}-wecom-secret`;
    case "slack": return `zeno-${dom}-slack-token`;
    default: return "";
  }
}

/** Extract unique `(domain, kind)` pairs successfully configured in an assistant turn's completed tool calls. */
export function extractConfiguredSources(
  toolCalls: ChatToolRecord[] | undefined,
  fallbackDomain?: string,
): ConfiguredSourceTarget[] {
  if (!toolCalls?.length) return [];
  const seen = new Map<string, ConfiguredSourceTarget>();
  for (const tc of toolCalls) {
    if (tc.status !== "complete" || isToolResultFailed(tc.summary)) continue;
    const { bare, args } = unwrapToolCall(tc.name, tc.arguments);
    if (bare !== "configure_source") continue;
    const kind = typeof args.kind === "string" ? args.kind.trim().toLowerCase() : "";
    if (!SETUP_CARD_KINDS.has(kind)) continue;
    const rawDom = typeof args.domain === "string" && args.domain.trim()
      ? args.domain.trim()
      : (fallbackDomain && fallbackDomain !== "all" ? fallbackDomain : "");
    if (!rawDom) continue;
    const key = `${rawDom}:${kind}`;
    seen.delete(key);
    seen.set(key, { domain: rawDom, kind });
  }
  return Array.from(seen.values());
}

export function extractEnabledMailAccounts(domain: DomainId, savedCfg: Record<string, unknown> | null): MailAcctView[] {
  if (!savedCfg || !Array.isArray(savedCfg.accounts)) return [];
  return savedCfg.accounts
    .filter((a): a is Record<string, unknown> => Boolean(a && typeof a === "object"))
    .map((a) => {
      const id = typeof a.id === "string" && a.id.trim() ? a.id.trim() : "main";
      return {
        id,
        label: typeof a.label === "string" && a.label.trim() ? a.label.trim() : id,
        username: typeof a.username === "string" ? a.username : "",
        keychain_service: typeof a.keychain_service === "string" && a.keychain_service.trim()
          ? a.keychain_service.trim()
          : mailKeychainService(domain, id),
        env_var: typeof a.env_var === "string" ? a.env_var : "",
        enabled: a.enabled !== false,
      };
    })
    .filter((a) => a.enabled);
}

// ---- Coalesced & short-TTL cached loaders so N cards in one thread don't trigger N × subprocess storms ----

const CACHE_TTL_MS = 1500;

let configCache: { at: number; data: ConfigResponse } | null = null;
let configInFlight: Promise<ConfigResponse> | null = null;

let discoveryCache: { at: number; data: SourceDiscovery } | null = null;
let batchQueue: {
  services: Set<string>;
  waiters: Array<{ resolve: (d: SourceDiscovery) => void; reject: (e: unknown) => void }>;
} | null = null;

const keychainCache = new Map<string, { at: number; configured: boolean }>();
const keychainInFlight = new Map<string, Promise<boolean>>();

export function invalidateSourceSetupCache(): void {
  configCache = null;
  discoveryCache = null;
  keychainCache.clear();
}

domainsConfigChanged.on(() => invalidateSourceSetupCache());

export async function fetchSetupConfigCached(force = false): Promise<ConfigResponse> {
  if (!force && configCache && Date.now() - configCache.at < CACHE_TTL_MS) {
    return configCache.data;
  }
  if (!force && configInFlight) return configInFlight;
  const req = fetchConfig()
    .then((data) => {
      configCache = { at: Date.now(), data };
      return data;
    })
    .finally(() => {
      if (configInFlight === req) configInFlight = null;
    });
  configInFlight = req;
  return req;
}

async function fetchSingleKeychainCached(service: string, force = false): Promise<boolean> {
  const svc = service.trim();
  if (!svc) return false;
  const hit = keychainCache.get(svc);
  if (!force && hit && Date.now() - hit.at < CACHE_TTL_MS) return hit.configured;
  const pending = !force ? keychainInFlight.get(svc) : undefined;
  if (pending) return pending;
  const req = getSourceKeychainStatus(svc)
    .then((res) => {
      const ok = Boolean(res.configured);
      keychainCache.set(svc, { at: Date.now(), configured: ok });
      return ok;
    })
    .catch(() => false)
    .finally(() => {
      if (keychainInFlight.get(svc) === req) keychainInFlight.delete(svc);
    });
  keychainInFlight.set(svc, req);
  return req;
}

function fetchDiscoveryBatched(services: string[], force = false): Promise<SourceDiscovery> {
  const clean = services.map((s) => s.trim()).filter(Boolean);
  if (
    !force
    && discoveryCache
    && Date.now() - discoveryCache.at < CACHE_TTL_MS
    && clean.every((s) => Object.prototype.hasOwnProperty.call(discoveryCache?.data.keychain ?? {}, s))
  ) {
    return Promise.resolve(discoveryCache.data);
  }
  return new Promise<SourceDiscovery>((resolve, reject) => {
    if (!batchQueue) {
      const current = {
        services: new Set<string>(clean),
        waiters: [{ resolve, reject }],
      };
      batchQueue = current;
      queueMicrotask(() => {
        if (batchQueue === current) batchQueue = null;
        discoverSources(Array.from(current.services))
          .then((data) => {
            discoveryCache = { at: Date.now(), data };
            for (const [k, v] of Object.entries(data.keychain ?? {})) {
              keychainCache.set(k, { at: Date.now(), configured: Boolean(v) });
            }
            for (const w of current.waiters) w.resolve(data);
          })
          .catch((err) => {
            for (const w of current.waiters) w.reject(err);
          });
      });
    } else {
      for (const s of clean) batchQueue.services.add(s);
      batchQueue.waiters.push({ resolve, reject });
    }
  });
}

/**
 * Loads credential readiness for a single collector card:
 * - `mail` / `dingtalk` / `slack`: queries only `/api/sources/keychain` (0 CLI subprocesses).
 * - CLI / Git collectors: coalesces concurrent calls into a single `/api/sources/discover` pass.
 */
export async function loadCollectorDiscovery(
  kind: string,
  services: string[],
  force = false,
): Promise<SourceDiscovery> {
  if (KEYCHAIN_ONLY_KINDS.has(kind)) {
    const entries = await Promise.all(
      Array.from(new Set(services.map((s) => s.trim()).filter(Boolean))).map(async (s) => [s, await fetchSingleKeychainCached(s, force)] as const),
    );
    const keychain: Record<string, boolean> = Object.fromEntries(entries);
    return {
      ok: true,
      macos: false,
      keychain_supported: true,
      lark_cli: { installed: false, profiles: [] },
      wecom_cli: { installed: false, profiles: [] },
      gh: { installed: false, authenticated: false },
      github_device_flow_ready: false,
      git_credentials: { cnb: false, github: false },
      git_remotes: { gitlab_hosts: [], cnb_repos: [], github_repos: [] },
      keychain,
    };
  }
  return fetchDiscoveryBatched(services, force);
}
