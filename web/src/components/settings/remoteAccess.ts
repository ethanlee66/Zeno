import type { RemoteCheckResponse, RemoteLanConfig, RemoteLanStatus, RemoteTailscaleResponse } from "../../types";

/** The host name out of what was typed or pasted (`https://pc.example.ts.net/` → `pc.example.ts.net`). */
export const cleanHost = (raw: string): string => raw.trim().replace(/^https:\/\//i, "").replace(/\/$/, "");
/** Without case, the default port or a trailing dot, as Tailscale reports it. */
export const bareHost = (host: string): string => host.toLowerCase().replace(/:443$/, "").replace(/\.$/, "");
export const isTailscaleHost = (host: string): boolean => /\.ts\.net\.?(:\d+)?$/i.test(host);

export interface RemoteFlowInput {
  enabled: boolean;
  listening: boolean;
  address: string;
  dirty: boolean;
  showTailscale: boolean;
  tailscale: RemoteTailscaleResponse | null;
  renamedTo: string | null;
  /** The answer for the current settings; null while there is none. */
  check: RemoteCheckResponse | null;
}

export interface RemoteFlowState {
  tailscaleReady: boolean;
  /** What the one button still has to do. */
  oneClickKind: "setup_all" | "enable_serve" | null;
  canRunCheck: boolean;
  canPair: boolean;
}

/** Set up, then check, then pair: what the current state allows. */
export function deriveRemoteFlow(input: RemoteFlowInput): RemoteFlowState {
  const { enabled, dirty, renamedTo, showTailscale, tailscale } = input;
  const running = tailscale?.state === "running";
  const tailscaleReady = running && tailscale.serving;
  let oneClickKind: RemoteFlowState["oneClickKind"] = null;
  if (showTailscale && running && !renamedTo && input.address) {
    if (!enabled || dirty) oneClickKind = "setup_all";
    else if (!tailscale.serving) oneClickKind = "enable_serve";
  }
  const canRunCheck = enabled && input.listening && !dirty && !renamedTo && (!showTailscale || tailscaleReady);
  return { tailscaleReady, oneClickKind, canRunCheck, canPair: canRunCheck && Boolean(input.check?.ok) };
}

/** The LAN listener runs with the saved settings and has an address for the pairing code. */
export const isLanReady = (config: RemoteLanConfig, status: RemoteLanStatus): boolean =>
  config.enabled && status.listening && status.port === config.port && status.address !== null;
