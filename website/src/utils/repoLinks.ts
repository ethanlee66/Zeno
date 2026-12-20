import type { Locale } from "../hooks/usePreferences";

export interface RepoLinks {
  repoUrl: string | null;
  releasesUrl: string;
  docsUrl: string;
  securityUrl: string;
  licenseUrl: string;
}

function detectGitHubRepoSlug(): string | null {
  const envSlug = import.meta.env.VITE_GITHUB_REPO;
  if (typeof envSlug === "string" && /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(envSlug.trim())) {
    return envSlug.trim();
  }

  if (typeof window !== "undefined") {
    const host = window.location.hostname.toLowerCase();
    if (host.endsWith(".github.io")) {
      const owner = host.slice(0, -".github.io".length);
      const firstSeg = window.location.pathname.split("/").filter(Boolean)[0];
      if (owner && firstSeg) {
        return `${owner}/${firstSeg}`;
      }
    }
  }

  return null;
}

export function getRepoLinks(locale: Locale): RepoLinks {
  const slug = detectGitHubRepoSlug();
  if (!slug) {
    return {
      repoUrl: null,
      releasesUrl: "#quickstart",
      docsUrl: "#quickstart",
      securityUrl: "#security",
      licenseUrl: "#quickstart",
    };
  }

  const base = `https://github.com/${slug}`;
  const docPath =
    locale === "zh-CN"
      ? "docs/zh-CN/configuration.md"
      : "docs/configuration.md";

  return {
    repoUrl: base,
    releasesUrl: `${base}/releases/latest`,
    docsUrl: `${base}/blob/main/${docPath}`,
    securityUrl: `${base}/blob/main/SECURITY.md`,
    licenseUrl: `${base}/blob/main/LICENSE`,
  };
}
