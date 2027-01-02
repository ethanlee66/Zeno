import type { Messages } from "../zh-CN";

const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const schedules = {
  create: "New",
  createTitle: "New scheduled task",
  editTitle: "Edit scheduled task",
  empty: "No scheduled tasks yet",
  examples: {
    unread: { label: "Sum up last night's unread messages every morning", prompt: "Sum up the unread messages since last night and list what needs me" },
    week: { label: "Review the to-dos finished this week every Friday", prompt: "Review the to-dos finished this week, grouped by workspace" },
    stale: { label: "Go through long-open to-dos on the 1st of each month", prompt: "List the to-dos without progress for more than a month and say what each one is stuck on" },
  },
  loadFailed: "Failed to load scheduled tasks",
  saveFailed: "Failed to save",
  enableFailed: "Failed to turn on",
  disableFailed: "Failed to turn off",
  runFailed: "Failed to run",
  deleteFailed: "Failed to delete",
  enable: (title: string) => `Enable "${title}"`,
  openTopic: "Open topic",
  runNow: "Run now",
  deleteTitle: (title: string) => `Delete "${title}"?`,
  deleteKeepsTopic: "Its topic is kept.",
  running: "Running",
  next: (when: string) => `Next ${when}`,
  done: (when: string) => `Done ${when}`,
  failed: (when: string) => `Failed ${when}`,
  stopped: (when: string) => `Stopped ${when}`,
  day: { today: "today", tomorrow: "tomorrow", yesterday: "yesterday" },
  date: (year: number | null, month: number, day: number) => `${MONTHS[month - 1] ?? month} ${day}${year === null ? "" : `, ${year}`}`,
  repeat: {
    daily: (time: string) => `Every day ${time}`,
    workdays: (time: string) => `Weekdays ${time}`,
    weekly: (days: number[], time: string) => `Every ${days.map((d) => DAYS[d - 1]).join(", ")} ${time}`,
    monthly: (day: number, time: string) => `Monthly on day ${day}, ${time}`,
    hours: (n: number) => (n === 1 ? "Every hour" : `Every ${n} hours`),
    minutes: (n: number) => `Every ${n} minutes`,
  },
  form: {
    prompt: "What to do",
    repeat: "Repeat",
    kinds: { daily: "Daily", weekly: "Weekly", monthly: "Monthly", interval: "Every", once: "Once" },
    time: "Time",
    weekdays: DAYS,
    weekdayAria: (d: number) => DAYS[d - 1],
    workdays: "Weekdays",
    dayOfMonth: "Day of the month",
    dayOption: (n: number) => `Day ${n}`,
    interval: "Interval",
    units: { minutes: "minutes", hours: "hours" },
    name: "Name",
    optional: "Optional",
    workspace: "Workspace",
    model: "Model",
  },
  issue: {
    prompt: "Write down what to do",
    days: "Pick at least one day",
    interval: "Between 5 minutes and 7 days",
    past: "This time has passed",
  },
} satisfies Messages["schedules"];

export default schedules;
