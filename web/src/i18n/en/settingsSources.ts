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
  events: {
    title: "Realtime events",
    hint: "These events trigger processing immediately and always follow this connection's space.",
    paused: "The connection is off, so realtime events are paused.",
    names: {
      "im.message.receive_v1": "Message received",
      "im.message.reaction.created_v1": "Reaction added to a message",
      "minutes.minute.generated_v1": "Minutes generated",
      "vc.note.generated_v1": "Meeting notes generated",
      "task.task.update_user_access_v2": "My tasks changed",
      "approval.task.status_changed_v4": "Approval task status changed",
    } as Record<string, string>,
    identity: { bot: "As bot", user: "As user", auto: "Automatic" },
    identityAria: (key: string) => `Identity for ${key}`,
    add: "Add another event",
    addConfirm: "Add",
    cancel: "Cancel",
    keyLabel: "Event key",
    keyInvalid: "An event key starts with a lowercase letter and has only lowercase letters, digits, underscores and dots (3–100 characters)",
    keyExists: "This event is already in the list",
    remove: "Remove event",
    removeAria: (key: string) => `Remove event ${key}`,
  },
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
