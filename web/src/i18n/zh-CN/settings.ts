import bot from "./settingsBot";
import brain from "./settingsBrain";
import domains from "./settingsDomains";
import status from "./settingsStatus";

// Settings dialog chrome (sections, language switcher). Panel copy lives in its own namespaces.
const settings = {
  title: "设置",
  description: "管理 Zeno 域与数据源、AI 引擎和运行状态",
  close: "关闭设置",
  sections: {
    domains: "域与数据源",
    brain: "AI 引擎",
    bot: "私人 Bot",
    evolution: "记忆与技能",
    status: "运行状态",
  },
  bot,
  brain,
  domains,
  status,
};

export default settings;
