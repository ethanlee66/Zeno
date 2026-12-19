import {
  forwardRef, useEffect, useImperativeHandle, useMemo, useRef, useState,
} from "react";
import {
  Check, ChevronDown, Folder, FolderGit2, GitBranch, Paperclip,
} from "lucide-react";
import { sendTodoAdeMessage } from "../../api";
import { useT } from "../../i18n";
import type { ActionProposal, DomainId, DomainRepo, RunnerModelsResponse } from "../../types";
import { errMsg } from "../../utils/common";
import type { ToastFn } from "../../utils/useTodoActions";
import { ZenoComposerBox } from "../ask/ZenoComposerBox";
import {
  EMPTY_RUNNER_SELECTION, loadRunnerModelsCached, RunnerModelPicker,
  subscribeRunnerModelsInvalidated, type RunnerModelSelection,
} from "../RunnerModelPicker";
import { Popover, PopoverContent, PopoverTrigger, Tooltip } from "../ui";
import { TodoAttachmentStrip } from "./TodoAttachmentStrip";
import { MAX_TODO_ATTACHMENTS, useTodoAttachments } from "./useTodoAttachments";

export interface TodoAdeComposerHandle {
  focus: () => void;
  prefill: (prompt: string) => void;
}

export interface TodoAdeComposerProps {
  domain: DomainId;
  todoId: string;
  repos: DomainRepo[];
  matchedRepo: DomainRepo | null;
  activeProposal: ActionProposal | null;
  proposalsLoaded?: boolean;
  sessionRunning: boolean;
  onSent: (proposal: ActionProposal, mode: "started" | "followup", todoMoved?: boolean) => void;
  onToast?: ToastFn;
}

type WorkspaceChoice = { kind: "repo"; repo: DomainRepo } | { kind: "session_dir" };

export const TodoAdeComposer = forwardRef<TodoAdeComposerHandle, TodoAdeComposerProps>(function TodoAdeComposer(
  {
    domain,
    todoId,
    repos,
    matchedRepo,
    activeProposal,
    proposalsLoaded = true,
    sessionRunning,
    onSent,
    onToast,
  },
  ref,
) {
  const tw = useT().todos.workbench;
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [wsOpen, setWsOpen] = useState(false);

  const [runnerModels, setRunnerModels] = useState<RunnerModelsResponse | null>(null);
  const [modelSel, setModelSel] = useState<RunnerModelSelection>(EMPTY_RUNNER_SELECTION);
  const userPickedModelRef = useRef(false);

  const hasBoundSession = Boolean(
    activeProposal
    && activeProposal.status === "executed"
    && !activeProposal.receipt?.workspace_reclaimed_at,
  );

  const att = useTodoAttachments({
    domain,
    todoId,
    proposalsLoaded,
    hasBoundSession,
    sending,
    onToast,
  });

  const existingRepos = useMemo(() => repos.filter((r) => r.exists), [repos]);
  const [manualWs, setManualWs] = useState<WorkspaceChoice | null>(null);

  useEffect(() => {
    setText("");
    setSending(false);
    setManualWs(null);
    userPickedModelRef.current = false;
    setModelSel(EMPTY_RUNNER_SELECTION);
  }, [domain, todoId]);

  useEffect(() => {
    if (userPickedModelRef.current || !activeProposal) return;
    const runnerId = activeProposal.receipt?.runner_id || undefined;
    const provider = activeProposal.receipt?.provider || activeProposal.payload.provider || "";
    const model = activeProposal.receipt?.model || activeProposal.payload.model || "";
    const optEntries = Object.entries(activeProposal.payload.model_options ?? {});
    const [optionId, optionValue] = optEntries[0] ?? [undefined, undefined];
    if (runnerId || provider || model) {
      setModelSel({ runnerId, provider, model, optionId, optionValue });
    }
  }, [
    activeProposal?.id,
    activeProposal?.receipt?.runner_id,
    activeProposal?.receipt?.provider,
    activeProposal?.receipt?.model,
    activeProposal?.payload.provider,
    activeProposal?.payload.model,
    activeProposal?.payload.model_options,
  ]);

  useEffect(() => {
    let cancelled = false;
    const sync = () => {
      void loadRunnerModelsCached()
        .then((res) => { if (!cancelled) setRunnerModels(res); })
        .catch(() => {});
    };
    sync();
    const unsub = subscribeRunnerModelsInvalidated(sync);
    return () => { cancelled = true; unsub(); };
  }, []);

  useImperativeHandle(ref, () => ({
    focus: () => {
      requestAnimationFrame(() => inputRef.current?.focus());
    },
    prefill: (prompt: string) => {
      setText(prompt);
      requestAnimationFrame(() => {
        const el = inputRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(prompt.length, prompt.length);
        }
      });
    },
  }), []);

  const effectiveWs: WorkspaceChoice = useMemo(() => {
    if (manualWs) return manualWs;
    if (matchedRepo) return { kind: "repo", repo: matchedRepo };
    return { kind: "session_dir" };
  }, [manualWs, matchedRepo]);

  const boundBranch = activeProposal?.receipt?.branch || "";
  const boundWorkspaceLabel = hasBoundSession
    ? (boundBranch || activeProposal?.payload.repo_name || tw.workspaceSessionDir)
    : effectiveWs.kind === "repo"
      ? effectiveWs.repo.name
      : tw.workspaceSessionDir;

  const placeholder = sessionRunning
    ? tw.runningPlaceholder
    : hasBoundSession
      ? tw.followupPlaceholder(boundBranch || undefined)
      : tw.placeholder;

  const canSend = (Boolean(text.trim()) || att.hasUserUploads)
    && !att.uploading
    && !sending
    && !sessionRunning;

  async function submit() {
    const body = text.trim();
    if ((!body && !att.hasUserUploads) || att.uploading || sending || sessionRunning) return;
    setSending(true);
    try {
      const modelOptions = modelSel.optionId && modelSel.optionValue
        ? { [modelSel.optionId]: modelSel.optionValue }
        : undefined;
      const includeModel = Boolean(modelSel.model) || (hasBoundSession && userPickedModelRef.current);
      const includeOptions = Boolean(modelOptions) || (hasBoundSession && userPickedModelRef.current);

      const res = await sendTodoAdeMessage({
        domain,
        todo_id: todoId,
        message: body,
        ...(hasBoundSession && activeProposal ? { proposal_id: activeProposal.id } : {}),
        ...(!hasBoundSession && effectiveWs.kind === "repo"
          ? { repo: effectiveWs.repo.path, use_worktree: effectiveWs.repo.is_git }
          : !hasBoundSession
            ? { workspace_kind: "session_dir" as const }
            : {}),
        ...(modelSel.runnerId ? { runner_id: modelSel.runnerId } : {}),
        ...(modelSel.provider ? { provider: modelSel.provider } : {}),
        ...(includeModel ? { model: modelSel.model } : {}),
        ...(includeOptions ? { model_options: modelOptions ?? {} } : {}),
        ...att.buildPayloadFields(),
      });
      userPickedModelRef.current = false;
      setText("");
      att.clearAfterSend();
      onSent(res.proposal, res.mode, res.todo_moved);
    } catch (err) {
      onToast?.(errMsg(err, tw.sendFailed));
    } finally {
      setSending(false);
    }
  }

  return (
    <div
      {...att.dragHandlers}
      className="beautiful-ui relative shrink-0 bg-gradient-to-t from-surface via-surface to-surface/0 px-6 pt-2 pb-4 text-ink sm:px-8"
    >
      <div className={`relative mx-auto max-w-[680px] rounded-2xl transition ${att.dragging ? "ring-2 ring-brand/40" : ""}`}>
        {att.dragging && (
          <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-2xl bg-surface/85 text-xs font-medium text-ink">
            {tw.dropHint}
          </div>
        )}
        <ZenoComposerBox
          variant="thread"
          value={text}
          onChange={setText}
          onSubmit={() => void submit()}
          onPaste={att.handlePaste}
          placeholder={placeholder}
          ariaLabel={tw.composerAria}
          disabled={sending}
          canSend={canSend}
          busy={sending || sessionRunning}
          streaming={sessionRunning}
          sendTooltip={att.uploading ? tw.attachUploading : tw.send}
          inputRef={inputRef}
          onEscape={() => inputRef.current?.blur()}
          topSlot={
            <TodoAttachmentStrip
              items={att.attachments}
              notes={hasBoundSession ? [] : att.notes}
              picks={att.picks}
              rechecking={att.rechecking}
              disabled={sending}
              onRemove={att.removeAttachment}
              onPickCandidate={att.pickCandidate}
              onRecheckWechat={att.recheckWechat}
            />
          }
          leftActions={
            <>
              <input
                ref={fileInputRef}
                type="file"
                multiple
                hidden
                onChange={(e) => {
                  att.addFiles(Array.from(e.target.files ?? []));
                  e.target.value = "";
                }}
              />
              <Tooltip content={tw.attachTip}>
                <button
                  type="button"
                  disabled={sending || att.attachments.length >= MAX_TODO_ATTACHMENTS}
                  onClick={() => fileInputRef.current?.click()}
                  aria-label={tw.attachAria}
                  className="flex size-7 shrink-0 items-center justify-center rounded-lg text-ink-2 transition hover:bg-hover-2 hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-default disabled:text-ink-3 disabled:hover:bg-transparent"
                >
                  <Paperclip className="h-3.5 w-3.5" aria-hidden="true" />
                </button>
              </Tooltip>

              {hasBoundSession ? (
                <Tooltip content={tw.workspaceLockedTip}>
                  <span className="inline-flex h-7 items-center gap-1.5 rounded-lg px-2 font-mono text-xs text-ink-2">
                    <GitBranch className="h-3.5 w-3.5 text-emerald-600" aria-hidden="true" />
                    <span className="max-w-[180px] truncate">{boundWorkspaceLabel}</span>
                  </span>
                </Tooltip>
              ) : (
                <Popover open={wsOpen} onOpenChange={setWsOpen}>
                  <PopoverTrigger asChild>
                    <button
                      type="button"
                      aria-label={tw.workspacePickAria}
                      className={`inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-xs transition focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/25 ${
                        wsOpen ? "bg-hover text-ink" : "text-ink-2 hover:bg-hover-2 hover:text-ink"
                      }`}
                    >
                      {effectiveWs.kind === "repo" ? (
                        <FolderGit2 className="h-3.5 w-3.5 text-ink-3" aria-hidden="true" />
                      ) : (
                        <Folder className="h-3.5 w-3.5 text-ink-3" aria-hidden="true" />
                      )}
                      <span className="max-w-[150px] truncate font-normal tracking-[-0.01em]">{boundWorkspaceLabel}</span>
                      {effectiveWs.kind === "repo" && effectiveWs.repo.is_git && (
                        <span className="rounded bg-inset px-1 py-0.5 text-2xs text-ink-3">{tw.worktreeTag}</span>
                      )}
                      <ChevronDown className="h-3 w-3 text-ink-3" aria-hidden="true" />
                    </button>
                  </PopoverTrigger>
                  <PopoverContent align="start" side="top" sideOffset={10} className="w-64 p-1">
                    <div role="menu" aria-label={tw.workspacePickAria}>
                      {existingRepos.length > 0 && (
                        <div className="max-h-[min(280px,calc(var(--radix-popover-content-available-height,320px)-48px))] space-y-0.5 overflow-y-auto overscroll-contain p-0.5">
                          {existingRepos.map((r) => {
                            const selected = effectiveWs.kind === "repo" && effectiveWs.repo.path === r.path;
                            return (
                              <button
                                key={r.path}
                                type="button"
                                role="menuitem"
                                onClick={() => { setManualWs({ kind: "repo", repo: r }); setWsOpen(false); }}
                                className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900"
                              >
                                <span className="flex min-w-0 items-center gap-2">
                                  <FolderGit2 className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                                  <span className="truncate font-medium">{r.name}</span>
                                </span>
                                <span className="flex shrink-0 items-center gap-1.5">
                                  {r.is_git && <span className="text-2xs text-stone-400">{tw.worktreeTag}</span>}
                                  {selected && <Check className="h-3.5 w-3.5 text-brand" aria-hidden="true" />}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      )}
                      <div className={existingRepos.length > 0 ? "mt-1 border-t border-stone-100 px-0.5 pt-1 pb-0.5" : "p-0.5"}>
                        <button
                          type="button"
                          role="menuitem"
                          onClick={() => { setManualWs({ kind: "session_dir" }); setWsOpen(false); }}
                          className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900"
                        >
                          <span className="flex min-w-0 items-center gap-2">
                            <Folder className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                            <span>{tw.workspaceSessionDir}</span>
                          </span>
                          {effectiveWs.kind === "session_dir" && <Check className="h-3.5 w-3.5 text-brand" aria-hidden="true" />}
                        </button>
                      </div>
                    </div>
                  </PopoverContent>
                </Popover>
              )}

              <RunnerModelPicker
                variant="inline"
                runnerModels={runnerModels}
                value={modelSel}
                onChange={(next) => {
                  userPickedModelRef.current = true;
                  setModelSel(next);
                }}
                disabled={sending || sessionRunning}
              />
            </>
          }
        />
      </div>
    </div>
  );
});
