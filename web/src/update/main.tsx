import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../index.css";
import { TooltipProvider } from "../components/ui";
import { I18nProvider, rereadLocale } from "../i18n";
import { initAppearance, rereadAppearance } from "../utils/appearance";
import { getUpdateWindowState, setUpdateWindowState } from "./store";
import { UpdateWindowApp } from "./UpdateWindowApp";

initAppearance();
// Sync locale and appearance changes made in the main console window.
window.addEventListener("storage", ({ key }) => {
  if (key === "zeno.locale") rereadLocale();
  else if (key?.startsWith("zeno.pref.")) rereadAppearance();
});

const bridge = window.zenoDesktop;
void bridge?.getUpdateState?.().then((st) => {
  // A state pushed meanwhile is newer than this answer.
  if (st && !getUpdateWindowState()) setUpdateWindowState(st);
}).catch(() => {});
bridge?.onUpdateState?.((st) => setUpdateWindowState(st));

window.addEventListener("keydown", (e) => {
  if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
  if (getUpdateWindowState()?.status === "installing") return;
  if (bridge?.closeUpdateWindow) void bridge.closeUpdateWindow();
  else window.close();
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <I18nProvider>
      <TooltipProvider>
        <UpdateWindowApp />
      </TooltipProvider>
    </I18nProvider>
  </StrictMode>,
);
