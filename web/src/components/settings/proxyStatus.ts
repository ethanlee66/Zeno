import type { Messages } from "../../i18n";
import type { RuntimeSettingsResponse } from "../../settingsTypes";

export interface ProxyStatus {
  tone: "neutral" | "success" | "warn";
  text: string;
  hint?: string;
}

/** What the settings page says about the proxy: the one really in use, not only the saved address. */
export function proxyStatus(
  configured: string,
  effective: RuntimeSettingsResponse["effective"] | null,
  tn: Messages["settings"]["general"]["network"],
): ProxyStatus {
  const proxy = effective?.proxy;
  if (proxy?.source === "env") {
    return {
      tone: proxy.reachable ? "success" : "warn",
      text: proxy.reachable ? tn.proxyEnvActive : tn.proxyEnvUnreachable,
      hint: configured ? tn.proxyEnvOverridesHint(proxy.url) : tn.proxyEnvHint(proxy.url),
    };
  }
  if (configured) {
    if (proxy?.source === "config") return { tone: "success", text: tn.proxyReachable };
    return {
      tone: "warn",
      text: tn.proxyUnreachable,
      hint: proxy ? tn.proxyFallbackSystemHint(proxy.url) : tn.proxyFallbackDirectHint,
    };
  }
  if (proxy) return { tone: "success", text: tn.proxySystemActive, hint: tn.proxySystemActiveHint(proxy.url) };
  if (effective?.system_proxy) {
    return { tone: "warn", text: tn.proxySystemUnreachable, hint: tn.proxySystemUnreachableHint(effective.system_proxy) };
  }
  return { tone: "neutral", text: tn.proxyUnset };
}
