import type { RemoteLanConfig, RemoteLanStatus, RemoteListenerStatus, RemoteTailscaleResponse, RemoteTunnelConfig } from "../../types";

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
}

export interface RemoteFlowState {
  tailscaleReady: boolean;
  /** What the one button still has to do. */
  oneClickKind: "setup_all" | "enable_serve" | null;
  canRunCheck: boolean;
}

/** Set up, then check (and only then pair): what the current state allows. */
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
  return { tailscaleReady, oneClickKind, canRunCheck };
}

/** The listener runs with the saved settings. */
export const isListening = (config: { enabled: boolean; port: number }, status: RemoteListenerStatus): boolean =>
  config.enabled && status.listening && status.port === config.port;

/** The LAN listener runs with the saved settings and has an address for the pairing code. */
export const isLanReady = (config: RemoteLanConfig, status: RemoteLanStatus): boolean =>
  isListening(config, status) && status.address !== null;

export type ProxyKind = "nginx" | "caddy";
/** For a proxy of one's own: passes on the name and the caller, holds no answers back, and lets attachments through. */
export const PROXY_EXAMPLES: Record<ProxyKind, (tunnel: RemoteTunnelConfig) => string> = {
  nginx: ({ host, port }) => `server {
  listen 443 ssl;
  server_name ${host};
  # ssl_certificate …; ssl_certificate_key …;

  location / {
    proxy_pass http://127.0.0.1:${port};
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_buffering off;
    proxy_read_timeout 120s;
    client_max_body_size 32m;
  }
}`,
  caddy: ({ host, port }) => `${host} {
  reverse_proxy 127.0.0.1:${port} {
    header_up X-Real-IP {remote_host}
  }
}`,
};
