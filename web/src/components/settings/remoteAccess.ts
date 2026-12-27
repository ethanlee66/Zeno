import type { RemoteCheckCode, RemoteCheckResponse, RemoteTailscaleResponse } from "../../types";

/** The host name out of what was typed or pasted (`https://pc.example.ts.net/` → `pc.example.ts.net`). */
export const cleanHost = (raw: string): string => raw.trim().replace(/^https:\/\//i, "").replace(/\/$/, "");
/** Without case, the default port or a trailing dot, as Tailscale reports it. */
export const bareHost = (host: string): string => host.toLowerCase().replace(/:443$/, "").replace(/\.$/, "");
export const isTailscaleHost = (host: string): boolean => /\.ts\.net\.?(:\d+)?$/i.test(host);

const REPO_RE = /^[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+$/;

/** Resolves a GitHub Releases URL for Android APK download without hardcoding any repository owner. */
export function resolveApkReleaseUrl(statusUrl?: string | null, desktopRepo?: string | null): string | null {
  if (statusUrl && /^https:\/\/github\.com\/[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+\/releases(\/latest)?$/.test(statusUrl)) {
    return statusUrl;
  }
  const repo = desktopRepo?.trim() ?? "";
  if (repo && !repo.includes("..") && REPO_RE.test(repo)) {
    return `https://github.com/${repo}/releases/latest`;
  }
  return null;
}

export interface RemoteFlowInput {
  enabled: boolean;
  listening: boolean;
  address: string;
  dirty: boolean;
  showTailscale: boolean;
  tailscale: RemoteTailscaleResponse | null;
  renamedTo: string | null;
  check: RemoteCheckResponse | null;
  checking: boolean;
}

export interface RemoteFlowState {
  tailscaleReady: boolean;
  oneClickKind: "setup_all" | "enable_serve" | null;
  canRunCheck: boolean;
  canPair: boolean;
  nextCheckAction: "enable_serve" | "recheck" | null;
}

const KNOWN_CHECK_CODES = new Set<RemoteCheckCode>([
  "remote_disabled",
  "listener_not_ready",
  "dns_failed",
  "tls_error",
  "serve_not_ready",
  "host_mismatch",
  "funnel_rejected",
  "proxy_interference",
  "timeout",
  "unexpected_response",
]);

export function asCheckCode(code?: string): RemoteCheckCode | null {
  return code && KNOWN_CHECK_CODES.has(code as RemoteCheckCode) ? (code as RemoteCheckCode) : null;
}

/** Derives one-click setup, connectivity precheck gate and pairing readiness from current state. */
export function deriveRemoteFlow(input: RemoteFlowInput): RemoteFlowState {
  const tailscaleRunning = input.tailscale?.state === "running";
  const tailscaleReady = Boolean(tailscaleRunning && input.tailscale?.serving);
  let oneClickKind: RemoteFlowState["oneClickKind"] = null;
  if (input.showTailscale && tailscaleRunning && !input.renamedTo && input.address) {
    if (!input.enabled || input.dirty) oneClickKind = "setup_all";
    else if (!input.tailscale?.serving) oneClickKind = "enable_serve";
  }
  const canRunCheck =
    input.enabled &&
    input.listening &&
    !input.dirty &&
    !input.renamedTo &&
    (!input.showTailscale || tailscaleReady);
  const canPair = canRunCheck && !input.checking && Boolean(input.check?.ok && input.check?.reachable);
  const failedCode = !input.checking && input.check && !input.check.reachable ? asCheckCode(input.check.code) : null;
  const nextCheckAction =
    failedCode === "serve_not_ready" && input.showTailscale && tailscaleRunning
      ? "enable_serve"
      : failedCode
        ? "recheck"
        : null;
  return { tailscaleReady, oneClickKind, canRunCheck, canPair, nextCheckAction };
}
