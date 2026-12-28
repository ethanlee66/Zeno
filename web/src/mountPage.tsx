import { StrictMode, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { TooltipProvider } from "./components/ui";
import { I18nProvider, rereadLocale } from "./i18n";
import { initAppearance, rereadAppearance } from "./utils/appearance";

/** Shows the page of a window next to the console. Language and appearance follow what is chosen in the console. */
export function mountPage(page: ReactNode): void {
  initAppearance();
  // The console is another window: a choice made there arrives here as a change of the shared storage.
  window.addEventListener("storage", ({ key }) => {
    if (key === "zeno.locale") rereadLocale();
    else if (key?.startsWith("zeno.pref.")) rereadAppearance();
  });
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <I18nProvider>
        <TooltipProvider>{page}</TooltipProvider>
      </I18nProvider>
    </StrictMode>,
  );
}
