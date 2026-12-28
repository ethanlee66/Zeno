import { mountPage } from "../mountPage";
import { getUpdateWindowState, setUpdateWindowState } from "./store";
import { UpdateWindowApp } from "./UpdateWindowApp";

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

mountPage(<UpdateWindowApp />);
