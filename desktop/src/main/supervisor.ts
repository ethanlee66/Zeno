import { ChildProcess, execFile, spawn } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { calendarHelperPath } from "./calendar";
import { t, type Locale } from "./i18n";
import { BoundedLogWriter } from "./logWriter";
import { PathWatchers, readWechatWatchFiles, tickArgs, TickScheduler } from "./tick";

export type DaemonKey = "feishu_events" | "wecom_events" | "feishu_bot" | "reminders" | "prescreen" | "catchup" | "housekeeping" | "memory_dream";
export type RhythmKind = "housekeeping" | "memory_dream";
export type RhythmMode = "housekeeping" | "memory-dream";
type KeepAliveKey = "web" | "feishu_events" | "wecom_events" | "feishu_bot";

export interface RhythmRule { enabled: boolean; time: string; days: number[] }
export interface SchedulesConfig {
  reminders: { enabled: boolean; intervalMinutes: number };
  /** Deterministic daily housekeeping (archive, recurring hints, memory checkup, search sync): fixed, not configurable. */
  housekeeping: RhythmRule;
  /** Nightly memory consolidation: time from `config/memory.json` `dreaming.time`, off when `dreaming.mode` is "off". */
  memory_dream: RhythmRule;
}
export interface DaemonStatusItem {
  key: DaemonKey; label: string; title: string; loaded: boolean;
  running: boolean; pid: string | null; last_exit: string | null; managed_by: "desktop";
}
export interface SupervisorStatusSnapshot {
  webRunning: boolean; webPid: number | null; webLastExit: number | null; daemons: DaemonStatusItem[];
}
export interface SupervisorOptions {
  codeDir: string; zenoRoot: string; backendDir: string; childPath: string; stateDir?: string;
  port: number; bridgeUrl: string; bridgeToken: string; externalServer?: boolean;
  onStatusChange?: (snapshot: SupervisorStatusSnapshot) => void;
  /** UI locale for daemon titles / messages (re-read on every status call); defaults to zh-CN. */
  getLocale?: () => Locale;
}

/** Daemon titles are localized in i18n.ts (`daemon.<key>`). */
const JOB_SPECS: Record<"web" | DaemonKey, readonly [suffix: string, logStem: string]> = {
  web: ["web", "launchd-web"],
  feishu_events: ["feishu-events", "launchd-feishu"],
  wecom_events: ["wecom-events", "launchd-wecom"],
  feishu_bot: ["feishu-bot", "launchd-feishu-bot"],
  reminders: ["reminders", "launchd-reminders"],
  prescreen: ["prescreen", "launchd-prescreen"],
  catchup: ["catchup", "launchd-catchup"],
  housekeeping: ["housekeeping", "launchd-housekeeping"],
  memory_dream: ["memory-dream", "launchd-memory-dream"],
};
const DAEMON_ORDER: DaemonKey[] = ["feishu_events", "wecom_events", "feishu_bot", "reminders", "prescreen", "catchup", "housekeeping", "memory_dream"];
const RHYTHM_KINDS: readonly RhythmKind[] = ["housekeeping", "memory_dream"];
const MAX_LOG_BYTES = 5 * 1024 * 1024;
const KEEP_LOG_BYTES = 1024 * 1024;
export const FEISHU_BOT_CONFIG_INVALID_EXIT = 1;
export const REMINDERS_MAX_INTERVAL_MINUTES = 10;
export const RHYTHM_GRACE_MS = 10 * 60_000;

const DEFAULT_SCHEDULES: SchedulesConfig = {
  reminders: { enabled: true, intervalMinutes: 2 },
  housekeeping: { enabled: true, time: "23:00", days: [1, 2, 3, 4, 5, 6, 7] },
  memory_dream: { enabled: true, time: "23:30", days: [1, 2, 3, 4, 5, 6, 7] },
};
const STRIP_ENV_EXACT = new Set(["ELECTRON_RUN_AS_NODE", "CLAUDECODE", "GEMINI_HOME", "CODEX_THREAD_ID"]);
const STRIP_ENV_PREFIXES = ["CLAUDE_CODE_", "ANTIGRAVITY_", "AGY_", "CODEX_SANDBOX"];

const pad2 = (n: number) => String(n).padStart(2, "0");
const formatYmd = (d: Date) => `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
const isAlive = (p?: ChildProcess) => Boolean(p?.pid && !p.killed && p.exitCode === null);

const jsonObjCache = new Map<string, { stamp: string; value: Record<string, unknown> | null }>();

function readJsonObj(filePath: string): Record<string, unknown> | null {
  try {
    const st = fs.statSync(filePath, { bigint: true });
    const stamp = `${st.ino}:${st.size}:${st.mtimeNs}:${st.ctimeNs}`;
    const hit = jsonObjCache.get(filePath);
    if (hit && hit.stamp === stamp) return hit.value;
    const raw = JSON.parse(fs.readFileSync(filePath, "utf-8"));
    const value = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : null;
    if (jsonObjCache.size > 64) jsonObjCache.clear();
    jsonObjCache.set(filePath, { stamp, value });
    return value;
  } catch {
    jsonObjCache.delete(filePath);
    return null;
  }
}

function readEventStateTimestampMs(zenoRoot: string, key: string): number {
  const raw = readJsonObj(path.join(zenoRoot, "state", "event_state.json"));
  const ts = raw && typeof raw[key] === "string" ? Date.parse(raw[key] as string) : NaN;
  return Number.isFinite(ts) ? ts : 0;
}

export function readBotEnabled(zenoRoot: string): boolean {
  const raw = readJsonObj(path.join(zenoRoot, "config", "bot.json"));
  if (!raw || raw.enabled !== true || !raw.feishu || typeof raw.feishu !== "object") return false;
  const f = raw.feishu as Record<string, unknown>;
  const profile = typeof f.profile === "string" ? f.profile.trim() : "";
  const owner = typeof f.owner_open_id === "string" ? f.owner_open_id.trim() : "";
  return profile.length > 0 && owner.startsWith("ou_");
}

/** Active WeCom stream bots as `(workspace#id, enabled, config)` from sources.json `connections`. A file still in the
 *  old `domains` layout has none until zeno-server migrates it at start. */
function wecomEntries(raw: Record<string, unknown>): Array<[string, boolean, Record<string, unknown>]> {
  const out: Array<[string, boolean, Record<string, unknown>]> = [];
  const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
  if (!Array.isArray(raw.connections)) return out;
  for (const c of raw.connections) {
    if (!isObj(c) || c.kind !== "wecom") continue;
    const ws = typeof c.workspace === "string" ? c.workspace.trim() : "";
    out.push([`${ws}#${typeof c.id === "string" ? c.id : ""}`, c.enabled === true, isObj(c.config) ? c.config : {}]);
  }
  return out.sort(([a], [b]) => a.localeCompare(b));
}

export function wecomStreamSignature(zenoRoot: string): string {
  const raw = readJsonObj(path.join(zenoRoot, "config", "sources.json"));
  if (!raw) return "";
  const active: string[] = [];
  for (const [key, enabled, cfg] of wecomEntries(raw)) {
    const botId = typeof cfg.bot_id === "string" ? cfg.bot_id.trim() : "";
    if (enabled && cfg.stream_enabled === true && botId.length > 0) {
      const str = (k: string) => (typeof cfg[k] === "string" ? (cfg[k] as string).trim() : "");
      active.push(`${key}|${botId}|${str("ws_url")}|${str("keychain_service")}|${str("env_var")}`);
    }
  }
  return active.length > 0 ? crypto.createHash("sha256").update(active.join("\n")).digest("hex") : "";
}

export function readWecomStreamEnabled(zenoRoot: string): boolean {
  return wecomStreamSignature(zenoRoot).length > 0;
}

export function botConfigSignature(zenoRoot: string): string {
  const h = crypto.createHash("sha256");
  for (const name of ["bot.json", "sources.json", "events.json"]) {
    h.update(`${name}\0`);
    try { h.update(fs.readFileSync(path.join(zenoRoot, "config", name))); } catch { h.update("<missing>"); }
    h.update("\0");
  }
  return h.digest("hex");
}

export const shouldRestartFeishuBot = (code: number | null, botEnabled: boolean): boolean =>
  botEnabled && code !== FEISHU_BOT_CONFIG_INVALID_EXIT;

/** New-message triage runs unless `triage_prescreen.enabled` is false; its other settings are read by the backend. */
export function readPrescreenEnabled(zenoRoot: string): boolean {
  const ps = readJsonObj(path.join(zenoRoot, "config", "events.json"))?.triage_prescreen;
  return !ps || typeof ps !== "object" || (ps as Record<string, unknown>).enabled !== false;
}

export function getCatchupSlotKey(now: Date): string | null {
  const day = now.getDay(), h = now.getHours();
  return day >= 1 && day <= 5 && (h === 12 || h === 18) && now.getMinutes() === 30 ? `${formatYmd(now)}-${pad2(h)}:30` : null;
}

export const isRemindersDue = (nowMs: number, lastRunMs: number, intervalMin: number, bootHoldUntilMs: number): boolean =>
  nowMs >= bootHoldUntilMs && (lastRunMs <= 0 || nowMs - lastRunMs >= Math.max(1, Math.min(REMINDERS_MAX_INTERVAL_MINUTES, intervalMin)) * 60_000);

/** `memory-dream` runs daily at `dreaming.time` (config/memory.json) unless `dreaming.mode` is "off". */
export function readMemoryDreamRule(zenoRoot: string): RhythmRule {
  const d = readJsonObj(path.join(zenoRoot, "config", "memory.json"))?.dreaming;
  const obj = (d && typeof d === "object" ? d : {}) as Record<string, unknown>;
  const fallback = DEFAULT_SCHEDULES.memory_dream;
  const time = typeof obj.time === "string" && /^([01]\d|2[0-3]):[0-5]\d$/.test(obj.time.trim()) ? obj.time.trim() : fallback.time;
  return { enabled: obj.mode !== "off", time, days: [...fallback.days] };
}

export function readSchedulesConfig(zenoRoot: string): SchedulesConfig {
  const raw = readJsonObj(path.join(zenoRoot, "config", "events.json"));
  if (!raw) return { ...structuredClone(DEFAULT_SCHEDULES), memory_dream: readMemoryDreamRule(zenoRoot) };
  // Only `schedules.reminders` is read; legacy brief keys (`morning_brief` …) are ignored.
  const sched = (raw.schedules && typeof raw.schedules === "object" ? raw.schedules : {}) as Record<string, unknown>;
  const rem = (sched.reminders && typeof sched.reminders === "object" ? sched.reminders : {}) as Record<string, unknown>;
  const n = Number(rem.interval_minutes);
  return {
    reminders: { enabled: rem.enabled !== false, intervalMinutes: Number.isFinite(n) ? Math.max(1, Math.min(REMINDERS_MAX_INTERVAL_MINUTES, Math.trunc(n))) : 2 },
    housekeeping: structuredClone(DEFAULT_SCHEDULES.housekeeping),
    memory_dream: readMemoryDreamRule(zenoRoot),
  };
}

export function getDueRhythmSlot(now: Date, rule: RhythmRule, kind: RhythmKind): { key: string; startMs: number } | null {
  if (!rule.enabled) return null;
  const m = /^(\d{2}):(\d{2})$/.exec(rule.time);
  if (!m) return null;
  const [h, min, nowMs] = [Number(m[1]), Number(m[2]), now.getTime()];
  for (const dayOffset of [0, -1]) {
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate() + dayOffset, h, min, 0, 0);
    const startMs = start.getTime();
    if (nowMs < startMs || nowMs > startMs + RHYTHM_GRACE_MS) continue;
    if (!rule.days.includes(start.getDay() === 0 ? 7 : start.getDay())) continue;
    return { key: `${kind}:${formatYmd(start)}-${rule.time}`, startMs };
  }
  return null;
}

export const matchRhythmSlot = (now: Date, rule: RhythmRule, kind: RhythmKind): string | null =>
  getDueRhythmSlot(now, rule, kind)?.key ?? null;

export function runDueRhythms(
  now: Date,
  sched: SchedulesConfig,
  consumedSlots: Map<RhythmKind, string>,
  readLastAtMs: (kind: RhythmKind) => number,
  trigger: (mode: RhythmMode, onFailed: () => void) => boolean,
): RhythmMode | null {
  for (const kind of RHYTHM_KINDS) {
    const slot = getDueRhythmSlot(now, sched[kind], kind);
    if (!slot) continue;
    const prev = consumedSlots.get(kind);
    if (prev === slot.key || prev === `${slot.key}#retried`) continue;
    if (readLastAtMs(kind) >= slot.startMs) { consumedSlots.set(kind, slot.key); continue; }
    const mode = kind.replaceAll("_", "-") as RhythmMode;
    const isRetry = prev === `${slot.key}#failed`;
    const onFailed = () => { if (consumedSlots.get(kind) === slot.key) consumedSlots.set(kind, `${slot.key}#failed`); };
    // A refusal means that kind's job is still running; kinds on other jobs still get their turn.
    if (!trigger(mode, onFailed)) continue;
    consumedSlots.set(kind, isRetry ? `${slot.key}#retried` : slot.key);
    return mode;
  }
  return null;
}

/** Same line format as the backend's `events::log_error` (parsed by `backend/src/setup/logs.rs`). */
export const errorLine = (message: string): string => `[${new Date().toISOString()}] [error] [desktop-supervisor] ${message}\n`;

/** Service env: data root (ZENO_ROOT) and code dir (ZENO_CODE_DIR: web dist, templates) are passed separately. */
export function buildChildEnv(
  opts: Pick<SupervisorOptions, "codeDir" | "zenoRoot" | "childPath" | "bridgeUrl" | "bridgeToken" | "stateDir">,
  baseEnv: NodeJS.ProcessEnv = process.env,
): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...baseEnv };
  // Windows carries `Path` (mixed case); drop any case-variant before writing `PATH` so they cannot collide.
  for (const k of Object.keys(env)) {
    if (k.toLowerCase() === "path" && k !== "PATH") delete env[k];
  }
  env.PATH = opts.childPath;
  env.LARK_CLI_NO_PROXY_WARN = "1";
  env.ZENO_SUPERVISOR_URL = opts.bridgeUrl;
  env.ZENO_SUPERVISOR_TOKEN = opts.bridgeToken;
  env.ZENO_ROOT = opts.zenoRoot;
  env.ZENO_CODE_DIR = opts.codeDir;
  env.ZENO_PI_NODE = process.execPath;
  const calendarBin = calendarHelperPath(opts.codeDir);
  if (fs.existsSync(calendarBin)) env.ZENO_CALENDAR_BIN = calendarBin;
  if (opts.stateDir) env.ZENO_STATE_DIR = opts.stateDir;
  for (const k of Object.keys(env)) {
    const upper = k.toUpperCase();
    if (STRIP_ENV_EXACT.has(upper) || STRIP_ENV_PREFIXES.some((p) => upper.startsWith(p))) delete env[k];
  }
  return env;
}

export class ZenoSupervisor {
  private readonly procs = new Map<string, ChildProcess>();
  private readonly lastExit = new Map<string, number>();
  private readonly restartTimers = new Map<string, NodeJS.Timeout>();
  private readonly backoffIndex = new Map<string, number>();
  private readonly lastRhythmSlots = new Map<RhythmKind, string>();
  private readonly logWriters = new Map<string, BoundedLogWriter>();
  private readonly watchers = new PathWatchers(() => this.ticks.noteChange());
  private readonly ticks = new TickScheduler({
    run: (mode, changed) => this.triggerRouterMode("prescreen", mode, () => this.ticks.onExit(), mode === "tick" ? tickArgs(this.wechatWatched(), changed) : []),
    autoAllowed: () => Date.now() >= this.bootHoldUntilMs && readPrescreenEnabled(this.opts.zenoRoot),
  });
  private wechatWatchFiles: string[] = [];
  private scheduleTimer: NodeJS.Timeout | null = null;
  private firstPassTimer: NodeJS.Timeout | null = null;
  private lastRemindersAtMs = 0;
  private bootHoldUntilMs = 0;
  private lastCatchupSlot: string | null = null;
  private stopped = false;
  private botInvalidConfigSig: string | null = null;
  private wecomStreamSig = "";

  constructor(private readonly opts: SupervisorOptions) {}

  private get stateDir(): string { return path.join(this.opts.zenoRoot, "state"); }
  private get queueDir(): string { return path.join(this.opts.zenoRoot, "inbox", "wechat", "queue"); }
  private binary(name: string): string { return path.join(this.opts.backendDir, process.platform === "win32" ? `${name}.exe` : name); }
  private emitChange(): void { this.opts.onStatusChange?.(this.getSnapshot()); }

  private keepAliveSpec(key: KeepAliveKey): { args: string[]; delays: number[] } {
    if (key === "web") {
      return { args: [this.binary("zeno-server"), "--web-dist", path.join(this.opts.codeDir, "web", "dist"), "--host", "127.0.0.1", "--port", String(this.opts.port)], delays: [2000, 5000, 15000] };
    }
    const mode = key === "feishu_bot" ? "feishu-bot" : key === "wecom_events" ? "wecom-stream" : "feishu-stream";
    return { args: [this.binary("zeno-event-router"), "--mode", mode], delays: [5000, 10000, 30000] };
  }

  private childEnv(): NodeJS.ProcessEnv { return buildChildEnv(this.opts); }

  private clearRestartTimer(key: string): void {
    const t = this.restartTimers.get(key);
    if (t) { clearTimeout(t); this.restartTimers.delete(key); }
  }

  /** A stopped supervisor stays stopped; switching the data folder creates a new one. */
  start(): void {
    if (this.stopped) return;
    fs.mkdirSync(this.opts.zenoRoot, { recursive: true });
    fs.mkdirSync(this.stateDir, { recursive: true });
    fs.mkdirSync(this.queueDir, { recursive: true });
    if (!this.opts.externalServer) this.startKeepAlive("web");
    this.startKeepAlive("feishu_events");
    this.syncWecomStreamDaemon();
    this.syncFeishuBotDaemon();
    this.lastRemindersAtMs = readEventStateTimestampMs(this.opts.zenoRoot, "last_reminders_at");
    this.bootHoldUntilMs = Date.now() + 15_000;
    this.syncWatchers();
    this.scheduleTimer = setInterval(() => this.tickSchedules(), 30_000);
    this.firstPassTimer = setTimeout(() => this.tickSchedules(), 15_500);
    this.emitChange();
  }

  private appendLog(filePath: string, chunk: Buffer | string): void {
    let w = this.logWriters.get(filePath);
    if (!w) {
      w = new BoundedLogWriter(filePath, MAX_LOG_BYTES, KEEP_LOG_BYTES);
      this.logWriters.set(filePath, w);
    }
    w.write(chunk);
  }

  private spawnJob(key: "web" | DaemonKey, scriptArgs: string[], onExit?: (code: number | null) => void): ChildProcess {
    const logStem = JOB_SPECS[key][1];
    const outLog = path.join(this.stateDir, `${logStem}.out.log`);
    const errLog = path.join(this.stateDir, `${logStem}.err.log`);
    const child = spawn(scriptArgs[0], scriptArgs.slice(1), {
      cwd: this.opts.zenoRoot, env: this.childEnv(), detached: false, windowsHide: true, stdio: ["ignore", "pipe", "pipe"],
    });
    this.procs.set(key, child);
    const startedAt = Date.now();
    this.emitChange();
    child.stdout?.on("data", (buf: Buffer) => this.appendLog(outLog, buf));
    child.stderr?.on("data", (buf: Buffer) => this.appendLog(errLog, buf));
    child.on("error", (err) => this.appendLog(errLog, errorLine(`spawn error: ${err.message}`)));
    child.on("exit", (code, sig) => {
      if (this.procs.get(key) === child) this.procs.delete(key);
      this.lastExit.set(key, code ?? (sig ? 1 : 0));
      if ((key === "web" || key === "feishu_events" || key === "wecom_events" || key === "feishu_bot") && Date.now() - startedAt > 60_000) {
        this.backoffIndex.set(key, 0);
      }
      this.emitChange();
      onExit?.(code);
    });
    return child;
  }

  private startKeepAlive(key: KeepAliveKey): void {
    if (this.stopped || this.procs.has(key)) return;
    this.clearRestartTimer(key);
    const { args, delays } = this.keepAliveSpec(key);
    this.spawnJob(key, args, (code) => {
      if (this.stopped) return;
      if (key === "wecom_events" && !readWecomStreamEnabled(this.opts.zenoRoot)) return;
      if (key === "feishu_bot") {
        if (!readBotEnabled(this.opts.zenoRoot)) return;
        if (!shouldRestartFeishuBot(code, true)) {
          this.botInvalidConfigSig = botConfigSignature(this.opts.zenoRoot);
          this.appendLog(path.join(this.stateDir, `${JOB_SPECS.feishu_bot[1]}.err.log`), errorLine("feishu-bot config invalid (exit 1); not restarting until config changes"));
          return;
        }
      }
      const idx = this.backoffIndex.get(key) ?? 0;
      const delay = delays[Math.min(idx, delays.length - 1)];
      this.backoffIndex.set(key, Math.min(idx + 1, delays.length - 1));
      this.restartTimers.set(key, setTimeout(() => { this.restartTimers.delete(key); this.startKeepAlive(key); }, delay));
    });
  }

  private botBlockedByInvalidConfig(): boolean {
    if (this.botInvalidConfigSig === null) return false;
    if (botConfigSignature(this.opts.zenoRoot) === this.botInvalidConfigSig) return true;
    this.botInvalidConfigSig = null;
    this.backoffIndex.set("feishu_bot", 0);
    return false;
  }

  private syncWecomStreamDaemon(): void {
    if (this.stopped) return;
    const sig = wecomStreamSignature(this.opts.zenoRoot);
    if (!sig) {
      this.wecomStreamSig = "";
      this.clearRestartTimer("wecom_events");
      const proc = this.procs.get("wecom_events");
      if (proc) void this.terminateChild(proc, 3000);
      return;
    }
    const changed = this.wecomStreamSig !== "" && this.wecomStreamSig !== sig;
    this.wecomStreamSig = sig;
    if (changed) {
      this.clearRestartTimer("wecom_events");
      const proc = this.procs.get("wecom_events");
      if (proc) {
        void this.terminateChild(proc, 3000).then(() => {
          if (this.procs.get("wecom_events") === proc) this.procs.delete("wecom_events");
          if (!this.stopped && wecomStreamSignature(this.opts.zenoRoot)) {
            this.backoffIndex.set("wecom_events", 0);
            this.startKeepAlive("wecom_events");
          }
        });
        return;
      }
    }
    if (!this.procs.has("wecom_events") && !this.restartTimers.has("wecom_events")) {
      this.startKeepAlive("wecom_events");
    }
  }

  private syncFeishuBotDaemon(): void {
    if (this.stopped) return;
    if (readBotEnabled(this.opts.zenoRoot)) {
      if (!this.botBlockedByInvalidConfig() && !this.procs.has("feishu_bot") && !this.restartTimers.has("feishu_bot")) {
        this.startKeepAlive("feishu_bot");
      }
      return;
    }
    this.clearRestartTimer("feishu_bot");
    const proc = this.procs.get("feishu_bot");
    if (proc) void this.terminateChild(proc, 3000);
  }

  /** Follow the backend's current list; the last known one stays while the state file cannot be read. */
  private syncWatchers(): void {
    this.wechatWatchFiles = readWechatWatchFiles(this.opts.zenoRoot) ?? this.wechatWatchFiles;
    this.watchers.sync([this.queueDir, ...this.wechatWatchFiles]);
  }

  /** Checked against the list as it is now: the last tick may have changed it since the watchers were synced. */
  private wechatWatched(): boolean {
    const files = readWechatWatchFiles(this.opts.zenoRoot);
    return files !== null && this.watchers.covers([this.queueDir, ...files]);
  }

  private triggerRouterMode(key: DaemonKey, mode: string, onExit?: (code: number | null) => void, extraArgs: string[] = []): boolean {
    if (this.stopped || this.procs.has(key)) return false;
    const child = this.spawnJob(key, [this.binary("zeno-event-router"), "--mode", mode, ...extraArgs], onExit);
    if (child.pid !== undefined) return true;
    // The program could not be started, so no `exit` event will free the job.
    this.procs.delete(key);
    this.emitChange();
    return false;
  }

  triggerPrescreenNow(): boolean { return this.ticks.runNow(); }

  triggerRemindersNow(): boolean {
    return this.triggerRouterMode("reminders", "reminders") && ((this.lastRemindersAtMs = Date.now()), true);
  }

  private tickSchedules(): void {
    if (this.stopped) return;
    const now = new Date(), nowMs = now.getTime();
    this.syncWecomStreamDaemon();
    this.syncFeishuBotDaemon();
    const sched = readSchedulesConfig(this.opts.zenoRoot);
    if (sched.reminders.enabled && isRemindersDue(nowMs, this.lastRemindersAtMs, sched.reminders.intervalMinutes, this.bootHoldUntilMs)) this.triggerRemindersNow();
    this.syncWatchers();
    this.ticks.pass();
    const slot = getCatchupSlotKey(now);
    if (slot && slot !== this.lastCatchupSlot) { this.lastCatchupSlot = slot; this.triggerRouterMode("catchup", "catchup"); }
    if (nowMs >= this.bootHoldUntilMs) {
      runDueRhythms(
        now, sched, this.lastRhythmSlots,
        (kind) => readEventStateTimestampMs(this.opts.zenoRoot, `last_${kind}_at`),
        // Housekeeping and dreaming each run on their own job, so neither waits on (or blocks) the other.
        (mode, onFailed) => this.triggerRouterMode(mode === "memory-dream" ? "memory_dream" : "housekeeping", mode, (c) => { if (c !== 0) onFailed(); }),
      );
    }
  }

  onResume(): void {
    if (this.stopped) return;
    const keys: KeepAliveKey[] = [
      ...(!this.opts.externalServer ? (["web"] as const) : []),
      "feishu_events",
      ...(readWecomStreamEnabled(this.opts.zenoRoot) ? (["wecom_events"] as const) : []),
      ...(readBotEnabled(this.opts.zenoRoot) && !this.botBlockedByInvalidConfig() ? (["feishu_bot"] as const) : []),
    ];
    for (const k of keys) {
      if (!this.procs.has(k)) { this.backoffIndex.set(k, 0); this.startKeepAlive(k); }
    }
    this.triggerRemindersNow();
    this.tickSchedules();
  }

  async waitForWebReady(timeoutMs = 12_000): Promise<boolean> {
    const deadline = Date.now() + timeoutMs;
    const url = `http://127.0.0.1:${this.opts.port}/api/health`;
    while (Date.now() < deadline && !this.stopped) {
      try { if ((await fetch(url, { signal: AbortSignal.timeout(800) })).status === 200) return true; } catch { /* retry */ }
      await new Promise((r) => setTimeout(r, 200));
    }
    return false;
  }

  async restartDaemon(name: string): Promise<{ ok: boolean; label?: string; error?: string }> {
    if (name !== "feishu-events" && name !== "wecom-events") return { ok: false, error: t(this.locale(), "daemon.restart_only") };
    const key = name === "wecom-events" ? "wecom_events" : "feishu_events";
    if (!this.daemonEnabled(key)) return { ok: false, error: t(this.locale(), "daemon.wecom_disabled") };
    this.clearRestartTimer(key);
    const existing = this.procs.get(key);
    if (existing) {
      await this.terminateChild(existing, 3000);
      if (this.procs.get(key) === existing) this.procs.delete(key);
    }
    if (!this.stopped) { this.backoffIndex.set(key, 0); this.startKeepAlive(key); }
    return { ok: true, label: `desktop.${name}` };
  }

  private locale(): Locale { return this.opts.getLocale?.() ?? "zh-CN"; }

  /** Whether the config runs this daemon at all; only the WeCom stream and the Feishu bot are opt-in. */
  private daemonEnabled(key: DaemonKey): boolean {
    if (key === "wecom_events") return readWecomStreamEnabled(this.opts.zenoRoot);
    return key !== "feishu_bot" || readBotEnabled(this.opts.zenoRoot);
  }

  getDaemonStatuses(): DaemonStatusItem[] {
    const locale = this.locale();
    return DAEMON_ORDER.map((key) => {
      const [suffix] = JOB_SPECS[key];
      const title = t(locale, `daemon.${key}`);
      const proc = this.procs.get(key);
      const pid = isAlive(proc) ? String(proc!.pid) : null;
      const exitCode = this.lastExit.get(key);
      return { key, label: `desktop.${suffix}`, title, loaded: this.daemonEnabled(key), running: pid !== null, pid, last_exit: exitCode !== undefined ? String(exitCode) : null, managed_by: "desktop" };
    });
  }

  getSnapshot(): SupervisorStatusSnapshot {
    const webProc = this.procs.get("web");
    return {
      webRunning: Boolean(this.opts.externalServer || isAlive(webProc)),
      webPid: webProc?.pid ?? null, webLastExit: this.lastExit.get("web") ?? null, daemons: this.getDaemonStatuses(),
    };
  }

  private terminateChild(child: ChildProcess, graceMs = 3000): Promise<void> {
    if (child.exitCode !== null || child.killed) return Promise.resolve();
    return new Promise((resolve) => {
      let settled = false;
      let killTimer: NodeJS.Timeout | undefined;
      const finish = () => { if (!settled) { settled = true; if (killTimer) clearTimeout(killTimer); resolve(); } };
      child.once("exit", finish);
      if (process.platform === "win32" && child.pid) {
        // Kill the entire Windows process tree so grandchildren (lark-cli, AI CLIs) are never orphaned.
        execFile("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true }, () => {
          try { if (child.exitCode === null) child.kill(); } catch { /* ignore */ }
        });
        killTimer = setTimeout(() => { try { if (child.exitCode === null) child.kill(); } catch { /* ignore */ } finish(); }, graceMs);
        return;
      }
      try { child.kill("SIGTERM"); } catch { return finish(); }
      killTimer = setTimeout(() => { try { if (child.exitCode === null) child.kill("SIGKILL"); } catch { /* ignore */ } finish(); }, graceMs);
    });
  }

  async stopAll(): Promise<void> {
    this.stopped = true;
    if (this.scheduleTimer) { clearInterval(this.scheduleTimer); this.scheduleTimer = null; }
    if (this.firstPassTimer) { clearTimeout(this.firstPassTimer); this.firstPassTimer = null; }
    this.ticks.stop();
    this.watchers.close();
    for (const timer of this.restartTimers.values()) clearTimeout(timer);
    this.restartTimers.clear();
    const children = Array.from(this.procs.values());
    this.procs.clear();
    await Promise.all(children.map((c) => this.terminateChild(c, 3000)));
    const writers = Array.from(this.logWriters.values());
    this.logWriters.clear();
    await Promise.all(writers.map((w) => w.close()));
    this.emitChange();
  }
}
