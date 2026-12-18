import type { Messages } from "../zh-CN";
import bot from "./settingsBot";
import coding from "./settingsCoding";
import brain from "./settingsBrain";
import domains from "./settingsDomains";
import general from "./settingsGeneral";
import status from "./settingsStatus";

const settings = {
  title: "Settings",
  description: "Manage Zeno domains and sources, AI engine, and service status",
  close: "Close settings",
  sections: {
    general: "General",
    domains: "Domains & sources",
    brain: "AI engine",
    bot: "Private bot",
    coding: "Task sessions",
    evolution: "Memory & skills",
    status: "Status",
  },
  general,
  bot,
  brain,
  coding,
  domains,
  status,
} satisfies Messages["settings"];

export default settings;
