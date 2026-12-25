import bot from "./settingsBot";
import coding from "./settingsCoding";
import brain from "./settingsBrain";
import domains from "./settingsDomains";
import sources from "./settingsSources";
import workspaces from "./settingsWorkspaces";
import general from "./settingsGeneral";
import remote from "./settingsRemote";
import status from "./settingsStatus";

// Settings dialog chrome (sections, language switcher). Panel copy lives in its own namespaces.
const settings = {
  title: "设置",
  description: "管理 Zeno 的数据源、AI 引擎和运行状态",
  close: "关闭设置",
  sections: {
    general: "通用",
    sources: "数据源",
    sourcesMulti: "数据源与工作区",
    brain: "AI 引擎",
    bot: "私人 Bot",
    coding: "任务会话",
    evolution: "记忆与技能",
    remote: "远程访问",
    status: "运行状态",
  },
  general,
  bot,
  brain,
  coding,
  domains,
  sources,
  workspaces,
  remote,
  status,
};

export default settings;
