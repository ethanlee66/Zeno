import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { fetchOverview, fetchOverviewStatus } from "./api";
import App from "./App";
import { DomainsProvider } from "./domains";
import { I18nProvider } from "./i18n";
import { migrateLegacyStorage } from "./legacy";
import { initAppearance, shareFirstAccent } from "./utils/appearance";
import { guardStrayDrops } from "./utils/strayDrops";

migrateLegacyStorage();
initAppearance();
void shareFirstAccent();
guardStrayDrops();
// Sent before React mounts; App joins these requests.
for (const load of [fetchOverview, fetchOverviewStatus]) load().catch(() => { /* App loads again and reports it */ });

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <I18nProvider>
      <DomainsProvider>
        <App />
      </DomainsProvider>
    </I18nProvider>
  </StrictMode>
);
