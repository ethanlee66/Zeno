import type { Messages } from "../zh-CN";

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

const sources = {
  total: (n: number) => (n > 0 ? `${plural(n, "source")} connected` : ""),
  add: "Add source",
  addPick: "Choose a source to connect",
  added: "Added",
  wechat: "WeChat",
  obsidian: "Obsidian vault",
  empty: "No sources connected yet. Click \"Add source\" to connect Feishu, GitHub, mail and more.",
  isNew: "New",
  unsaved: "Unsaved",
  edit: "Configure",
  removed: (label: string) => `Removed "${label}" from the draft (applies on save)`,
  workspace: "Workspace:",
  workspaceAria: (label: string) => `Workspace of ${label}`,
  workspaceTaken: "This workspace already has one",
  moveTitle: (label: string, to: string) => `Move "${label}" to "${to}"?`,
  moveDesc: "After saving, snapshots already collected in the old workspace are archived (no longer readable there), and the next sync collects again in the new workspace.",
  moveConfirm: "Move",
  assignDenied: "Added to the draft, but this chat is blocked and still won't be collected",
  assignShadowed: (kw: string, to: string) => `Added to the draft, but keyword "${kw}" in an earlier rule matches first, so it still goes to ${to}`,
  assignDone: (chat: string, to: string) => `Added to draft: ${chat} → ${to} (remember to save)`,
  dialog: {
    aria: (label: string) => `Configure source ${label}`,
    description: "Edit a source connection",
    closeAria: "Close source settings",
    label: "Name",
    thisDirty: "This source has unsaved changes",
    otherDirty: "Other settings have unsaved changes",
  },
} satisfies Messages["settings"]["sources"];

export default sources;
