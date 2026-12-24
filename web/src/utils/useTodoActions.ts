import { useCallback, useRef, useState } from "react";
import { ApiError, toggleTodo, updateTodo } from "../api";
import { tr } from "../i18n";
import type { DomainId, TodoConflictBody, TodoItem, TodoWriteResult } from "../types";
import { errMsg } from "./common";
import type { ToastAction, ToastFn, ToastOptions, ToastTone } from "./toast";
import { formatWhen, shortText } from "./todoMeta";

export type { ToastAction, ToastFn, ToastOptions, ToastTone };
export type ReplaceTodosFn = (domain: DomainId, todos: TodoItem[], version?: string) => void;
export type PatchTodoFn = (todo: TodoItem, version?: string) => void;

/** Toast for a 409 version conflict (active locale). */
export const todoConflictMsg = (): string => tr().todos.conflict;
export const todoKey = (item: Pick<TodoItem, "domain" | "id">): string => `${item.domain}:${item.id}`;

export function useTodoActions({ onChanged, onToast, onTodosReplaced, onTodoPatched }: { onChanged: () => void; onToast: ToastFn; onTodosReplaced?: ReplaceTodosFn; onTodoPatched?: PatchTodoFn }) {
  const [busyKey, setBusyKey] = useState("");
  const chainRef = useRef(new Map<string, string>());

  const resolveVersion = useCallback((domain: DomainId, version: string) => {
    let cur = version;
    for (let i = 0; i < 32; i++) { const next = chainRef.current.get(`${domain}|${cur}`); if (!next || next === cur) break; cur = next; }
    return cur;
  }, []);

  const run = useCallback(async (item: Pick<TodoItem, "domain" | "id" | "version">, call: (version: string) => Promise<TodoWriteResult>): Promise<TodoWriteResult | null> => {
    const sent = resolveVersion(item.domain, item.version || "");
    setBusyKey(todoKey(item));
    try {
      const res = await call(sent);
      if (sent && res.version && res.version !== sent) chainRef.current.set(`${item.domain}|${sent}`, res.version);
      if (res.ok && res.todo && onTodoPatched) onTodoPatched(res.todo, res.version);
      onChanged();
      return res;
    } catch (err) {
      if (err instanceof ApiError && err.status === 409) {
        const body = err.data as Partial<TodoConflictBody> | null;
        if (body && Array.isArray(body.todos) && onTodosReplaced) onTodosReplaced(item.domain, body.todos, body.version); else onChanged();
        onToast(todoConflictMsg(), { tone: "error" });
      } else {
        onToast(errMsg(err, tr().todos.updateFailed), { tone: "error" });
        if (err instanceof ApiError && err.status === 404) onChanged();
      }
      return null;
    } finally { setBusyKey(""); }
  }, [onChanged, onToast, onTodoPatched, onTodosReplaced, resolveVersion]);

  const toggle = useCallback(async (item: TodoItem): Promise<boolean> => {
    const restoringRejected = item.done && item.rejected;
    const res = await run(item, (version) => restoringRejected
      ? updateTodo({ domain: item.domain, id: item.id, version, done: false, rejected: false })
      : toggleTodo({ domain: item.domain, id: item.id, version }));
    if (!res?.ok || !res.todo) return false;
    const after = res.todo;
    const t = tr().todos;
    onToast(t.toggled(after.done, shortText(after.text)), {
      action: {
        label: t.undo,
        run: () => {
          void run({ domain: after.domain, id: after.id, version: res.version }, (version) =>
            updateTodo({ domain: after.domain, id: after.id, version, done: item.done, ...(restoringRejected ? { rejected: true } : {}) }),
          ).then((u) => { if (u?.ok) onToast(tr().todos.undone); });
        },
      },
    });
    return true;
  }, [run, onToast]);

  const setDue = useCallback(async (item: TodoItem, due: string | null): Promise<boolean> => {
    const res = await run(item, (version) => updateTodo({ domain: item.domain, id: item.id, version, due }));
    if (!res?.ok) return false;
    onToast(due && res.todo?.due ? tr().todos.dueSet(formatWhen(res.todo.due, res.todo.due_has_time)) : tr().todos.dueCleared);
    return true;
  }, [run, onToast]);

  const setSnooze = useCallback(async (item: TodoItem, snooze: string | null): Promise<boolean> => {
    const prevSnooze = item.snooze ?? null;
    const res = await run(item, (version) => updateTodo({ domain: item.domain, id: item.id, version, snooze }));
    if (!res?.ok) return false;
    const after = res.todo ?? item;
    const t = tr().todos;
    const msg = snooze && res.todo?.snooze ? t.snoozed(formatWhen(res.todo.snooze, true), shortText(item.text, 20)) : t.snoozeCleared;
    onToast(msg, {
      action: {
        label: t.undo,
        run: () => {
          void run({ domain: after.domain, id: after.id, version: res.version }, (version) =>
            updateTodo({ domain: after.domain, id: after.id, version, snooze: prevSnooze }),
          ).then((u) => { if (u?.ok) onToast(tr().todos.undone); });
        },
      },
    });
    return true;
  }, [run, onToast]);

  return { busyKey, toggle, setDue, setSnooze };
}
