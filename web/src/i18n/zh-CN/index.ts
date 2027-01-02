import ask from "./ask";
import changes from "./changes";
import common from "./common";
import crews from "./crews";
import errors from "./errors";
import evolution from "./evolution";
import memory from "./memory";
import misc from "./misc";
import notes from "./notes";
import onboarding from "./onboarding";
import plugins from "./plugins";
import schedules from "./schedules";
import settings from "./settings";
import shell from "./shell";
import sources from "./sources";
import todos from "./todos";
import tray from "./tray";
import usage from "./usage";
import verify from "./verify";
import wechat from "./wechat";
import worktrees from "./worktrees";

/** Source-of-truth dictionary. Other locales must satisfy `Messages` (same keys, same function signatures). */
const zhCN = { ask, changes, common, crews, errors, evolution, memory, misc, notes, onboarding, plugins, schedules, todos, tray, verify, settings, shell, sources, wechat, usage, worktrees };

export type Messages = typeof zhCN;
export default zhCN;
