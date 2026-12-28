import { mountPage } from "../mountPage";
import "./tray.css";
import { panelShown, setAttention } from "./store";
import { TrayPanel } from "./TrayPanel";

const panel = window.zenoDesktop?.panel;
panel?.onAttention((attention) => setAttention(attention));
panel?.onShow(panelShown);
window.addEventListener("keydown", (e) => { if (e.key === "Escape" && !e.defaultPrevented && !e.isComposing) panel?.hide(); });

mountPage(<TrayPanel />);
