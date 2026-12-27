import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../index.css";
import "./tray.css";
import { TooltipProvider } from "../components/ui";
import { I18nProvider, rereadLocale } from "../i18n";
import { initAppearance, rereadAppearance } from "../utils/appearance";
import { panelShown, setAttention } from "./store";
import { TrayPanel } from "./TrayPanel";

initAppearance();
// The console is another window: what is chosen there arrives here as a change of the shared storage.
window.addEventListener("storage", ({ key }) => {
  if (key === "zeno.locale") rereadLocale();
  else if (key?.startsWith("zeno.pref.")) rereadAppearance();
});

const panel = window.zenoDesktop?.panel;
panel?.onAttention((attention) => setAttention(attention));
panel?.onShow(panelShown);
window.addEventListener("keydown", (e) => { if (e.key === "Escape" && !e.defaultPrevented && !e.isComposing) panel?.hide(); });

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <I18nProvider>
      <TooltipProvider>
        <TrayPanel />
      </TooltipProvider>
    </I18nProvider>
  </StrictMode>,
);
