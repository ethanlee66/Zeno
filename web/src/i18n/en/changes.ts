import type { Messages } from "../zh-CN";

const files = (n: number) => (n === 1 ? "1 file" : `${n} files`);

const changes: Messages["changes"] = {
  session: "Session",
  changes: "Changes",
  changed: (n) => `Changed ${files(n)}`,
  view: "View changes",
  placeholder: "Say what you think of the changes, like “reword this” or “merge”",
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
