// Settings → 数据源 (SourcesConfigPanel): connection cards, add menu, connection dialog. Single-space copy never
// mentions workspaces; the workspace strings are only rendered once isolated workspaces exist.
const sources = {
  total: (n: number) => (n > 0 ? `已接入 ${n} 个数据源` : ""),
  add: "添加数据源",
  addPick: "选择要接入的数据源",
  added: "已添加",
  wechat: "微信",
  obsidian: "Obsidian 笔记库",
  empty: "还没有接入数据源。点击「添加数据源」连接飞书、GitHub、邮箱等。",
  isNew: "新增",
  unsaved: "未保存",
  edit: "配置",
  removed: (label: string) => `已从草稿移除「${label}」（保存后生效）`,
  workspace: "工作区：",
  workspaceAria: (label: string) => `${label} 所属工作区`,
  workspaceTaken: "该工作区已有同类连接",
  moveTitle: (label: string, to: string) => `把「${label}」改到「${to}」？`,
  moveDesc: "保存后，原工作区里已采集的快照会被归档（不再在原工作区可读），下次同步会在新工作区重新采集。",
  moveConfirm: "改归属",
  assignDenied: "已加入草稿，但该会话在黑名单中，仍不会采集",
  assignShadowed: (kw: string, to: string) => `已加入草稿，但排在前面的规则关键词「${kw}」先命中，仍归入 ${to}`,
  assignDone: (chat: string, to: string) => `已加入草稿：${chat} → ${to}（记得保存）`,
  dialog: {
    aria: (label: string) => `配置数据源 ${label}`,
    description: "编辑数据源连接",
    closeAria: "关闭数据源配置弹窗",
    label: "名称",
    thisDirty: "当前数据源有未保存草稿",
    otherDirty: "其它设置有未保存草稿",
  },
};

export default sources;
