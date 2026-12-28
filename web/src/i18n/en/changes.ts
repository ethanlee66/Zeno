import type { Messages } from "../zh-CN";

const files = (n: number) => (n === 1 ? "1 file" : `${n} files`);

const changes: Messages["changes"] = {
  changes: "Changes",
  changed: (n) => `Changed ${files(n)}`,
  view: "View changes",
  openTip: "View in a new window",
  windowFailed: "The changes window did not open. Try again",
  noSession: "No session was given",
  none: "No code changes",
  fileList: "Changed files",
  resizeList: "Resize the file list",
  filter: "Filter files",
  noMatch: "No matching files",
  previous: "Previous file",
  next: "Next file",
  files,
  against: (target) => `compared with ${target}`,
  branchAgainst: (branch, target) => `${branch}, compared with ${target}`,
  uncommitted: (n) => `${files(n)} not committed`,
  notListed: (n) => `${files(n)} more not listed`,
  inPlace: "Changed directly in your repository, so your own changes may be included",
  merged: (target) => (target ? `All changes are in ${target}` : "All changes are merged"),
  removed: "; the worktree was removed",
  noBase: "Cannot compare: it is unclear where this branch started",
  gitFailed: "Cannot compare: reading from git failed",
  status: { added: "Added", deleted: "Deleted", renamed: "Renamed" },
  notShown: { binary: "Image or binary", generated: "Generated", large: "Too large", link: "Link" },
  notShownHint: "The content of this file is not shown here. You can read it in your editor",
  loading: "Reading the changes",
  unchanged: (n) => (n === 1 ? "1 unchanged line" : `${n} unchanged lines`),
  noLines: "No lines to show",
  diffFailed: (why) => (why ? `Could not read the changes: ${why}` : "Could not read the changes"),
  retry: "Try again",
  openWith: (app) => `Open in ${app}`,
  showFolder: (app) => (app === "Finder" ? "Show in Finder" : "Open folder"),
  folderApp: (app) => app,
  chooseApp: "Choose an app",
  openFailed: "Could not open it",
};

export default changes;
