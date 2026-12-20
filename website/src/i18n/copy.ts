import type { Locale } from "../hooks/usePreferences";
import { EN_COPY } from "./en";
import type { EcosystemItem, SiteCopy } from "./types";
import { ZH_CN_COPY } from "./zhCN";

export type { EcosystemItem, SiteCopy };

export const SITE_COPY: Record<Locale, SiteCopy> = {
  "zh-CN": ZH_CN_COPY,
  en: EN_COPY,
};
