import { useRef, useState } from "react";
import { deleteScheduledTask, enableScheduledTask, fetchRuntimeSettings, fetchScheduledTasks, runScheduledTask, saveScheduledTask } from "../../api";
import { tr } from "../../i18n";
import type { ScheduledTask, ScheduledTaskPayload } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/toast";
import { usePolling } from "../../utils/usePolling";
import { wallAt } from "./scheduleText";

const POLL_MS = 10_000, RUNNING_POLL_MS = 3_000;

/** The list, kept current while the page is open; changes show at once and are taken back when the server refuses them. */
export function useScheduledTasks({ onRunsChanged, onToast }: { onRunsChanged: () => void; onToast: ToastFn }) {
  const [tasks, setTasks] = useState<ScheduledTask[] | null>(null);
  const [error, setError] = useState("");
  /** Of the home time zone; null until it is known. */
  const [offset, setOffset] = useState<string | null>(null);
  const [now, setNow] = useState(() => wallAt(null, new Date()));
  /** Changes under way, and how many have ended: a list asked for before the last one ended would show the state before it. */
  const pending = useRef(0);
  const changes = useRef(0);
  const running = useRef("");

  const load = async (fresh = false, signal?: AbortSignal) => {
    const at = changes.current;
    try {
      const res = await fetchScheduledTasks(fresh);
      if (signal?.aborted || pending.current > 0 || at !== changes.current) return;
      setTasks(res.tasks);
      setError("");
      const ids = res.tasks.filter((task) => task.running).map((task) => task.id).sort().join();
      if (ids !== running.current) { running.current = ids; onRunsChanged(); }
    } catch (err) {
      if (!signal?.aborted) setError(errMsg(err, tr().schedules.loadFailed));
    } finally {
      setNow(wallAt(offset, new Date()));
    }
  };
  usePolling((signal) => load(false, signal), tasks?.some((task) => task.running) ? RUNNING_POLL_MS : POLL_MS);
  usePolling(async () => {
    const home = (await fetchRuntimeSettings()).effective.home_offset;
    setOffset(home);
    setNow(wallAt(home, new Date()));
  }, "once");

  const replace = (next: ScheduledTask) => setTasks((list) => list?.map((task) => (task.id === next.id ? next : task)) ?? null);

  const change = async (task: ScheduledTask, shown: Partial<ScheduledTask>, send: () => Promise<{ task: ScheduledTask }>, failed: string) => {
    pending.current++;
    replace({ ...task, ...shown });
    try {
      replace((await send()).task);
    } catch (err) {
      replace(task);
      onToast(errMsg(err, failed), { tone: "error" });
    }
    pending.current--;
    changes.current++;
    await load(true);
  };

  return {
    tasks, error,
    /** Wall clock of the home time zone. */
    now,
    offset,
    reload: () => load(true),
    setEnabled: (task: ScheduledTask, enabled: boolean) => change(
      task, { enabled, ...(enabled ? {} : { next_at: null }) }, () => enableScheduledTask(task.id, enabled),
      enabled ? tr().schedules.enableFailed : tr().schedules.disableFailed,
    ),
    run: (task: ScheduledTask) => change(task, { running: true }, () => runScheduledTask(task.id), tr().schedules.runFailed),
    /** Throws when it was not saved. */
    save: async (payload: ScheduledTaskPayload) => {
      const { task } = await saveScheduledTask(payload);
      changes.current++;
      setTasks((list) => (payload.id ? list?.map((x) => (x.id === task.id ? task : x)) ?? null : [task, ...(list ?? [])]));
      void load(true);
    },
    remove: async (task: ScheduledTask) => {
      try {
        await deleteScheduledTask(task.id);
        changes.current++;
        setTasks((list) => list?.filter((x) => x.id !== task.id) ?? null);
      } catch (err) {
        onToast(errMsg(err, tr().schedules.deleteFailed), { tone: "error" });
      }
      await load(true);
    },
  };
}
