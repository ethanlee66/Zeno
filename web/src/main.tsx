import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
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

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <I18nProvider>
      <DomainsProvider>
        <App />
      </DomainsProvider>
    </I18nProvider>
  </StrictMode>
);
