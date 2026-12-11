import type { Messages } from "../zh-CN";
import bot from "./settingsBot";
import brain from "./settingsBrain";
import domains from "./settingsDomains";
import status from "./settingsStatus";

const settings = {
  title: "Settings",
  description: "Manage Zeno domains and sources, AI engine, and service status",
  close: "Close settings",
  sections: {
    domains: "Domains & sources",
    brain: "AI engine",
    bot: "Private bot",
    evolution: "Memory & skills",
    status: "Status",
  },
  bot,
  brain,
  domains,
  status,
} satisfies Messages["settings"];

export default settings;
