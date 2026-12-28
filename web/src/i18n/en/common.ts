import type { Messages } from "../zh-CN";

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

const common = {
  ok: "OK",
  cancel: "Cancel",
  close: "Close",
  save: "Save",
  delete: "Delete",
  add: "Add",
  edit: "Edit",
  refresh: "Refresh",
  retry: "Retry",
  enabled: "Enabled",
  disabled: "Disabled",
  all: "All",
  clear: "Clear",
  pleaseSelect: "Select…",
  unsavedDraft: "Unsaved changes",
  loadReposFailed: "Failed to load repositories",
  openFileFailed: "Failed to open file",
  items: (n: number) => `${n} ${n === 1 ? "item" : "items"}`,
  resizeHint: "Drag to resize · double-click to reset",
  color: {
    presets: "Preset colors",
    takenByOther: (c: string) => `${c} (used by another workspace)`,
    customHex: "Custom color (hex)",
    shade: "Shade",
    hue: "Hue",
    channels: ["Red", "Green", "Blue"],
  },
  date: {
    weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
    hourOption: (h: string) => h,
    minuteOption: (m: string) => `:${m}`,
    today: "Today",
    tomorrow: "Tomorrow",
    thisFriday: "Friday",
    nextMonday: "Next Mon",
    prevMonth: "Previous month",
    nextMonth: "Next month",
    monthTitle: (year: number, month: number) => `${MONTHS[month]} ${year}`,
    hour: "Hour",
    minute: "Minute",
    clearTime: "Clear time",
  },
  language: {
    saveFailed: (err: string) => `Couldn't save the language preference to the backend: ${err}`,
  },
} satisfies Messages["common"];

export default common;
