import { forwardRef, useCallback, useImperativeHandle, useRef, useState, type ReactNode } from "react";
import {
  ArrowUp, Check, ChevronDown, Folder, FolderGit2, FolderOpen, FolderPlus, GitBranch, Loader2, Paperclip, Square, X,
} from "lucide-react";
import { useT } from "../../i18n";
import type { DomainId } from "../../types";
import { ZenoComposerBox } from "../ask/ZenoComposerBox";
import { invalidateRunnerModelsCache, RunnerModelPicker } from "../RunnerModelPicker";
import { TodoAttachmentStrip } from "../todo-workbench/TodoAttachmentStrip";
import { MAX_TODO_ATTACHMENTS } from "../todo-workbench/useTodoAttachments";
import { Popover, PopoverContent, PopoverTrigger, Switch, Tooltip } from "../ui";
import { nextInputView } from "./nextInput";
import { SessionNextInput } from "./SessionNextInput";
import { SessionQueueStrip } from "./SessionQueueStrip";
import type { AgentSessionHandle } from "./sessionTypes";
import type { AgentSessionController } from "./useAgentSession";

export interface SessionComposerProps {
  domain: DomainId;
  controller: AgentSessionController;
  extraLeftActions?: ReactNode;
}

export const SessionComposer = forwardRef<AgentSessionHandle, SessionComposerProps>(function SessionComposer(
  { domain, controller, extraLeftActions },
  ref,
) {
  const tw = useT().todos.workbench;
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [wsOpen, setWsOpen] = useState(false);

  const {
    inputRef,
    activeProposal,
    effectiveRunning,
    hasBoundSession,
    text,
    setText,
    sending,
    stopping,
    att,
    existingRepos,
    visibleCustomDirs,
    matchedRepo,
    activeBoundRepo,
    effectiveWs,
    setManualWs,
    pickingDir,
    useWorktree,
    setUseWorktree,
    handlePickLocalDirectory,
    removeCustomDir,
    activeStreamBranch,
    runnerModels,
    defaultSelection,
    modelSel,
    pickModel,
    queue,
    queueBusyId,
    resumingQueue,
    nextInput,
    submit,
    sendSuggestion,
    handleStop,
    handleQueueRemove,
    handleQueueResume,
  } = controller;

  const fillInput = useCallback((prompt: string) => {
    setText(prompt);
    requestAnimationFrame(() => {
      const el = inputRef.current;
      if (el) {
        el.focus();
        el.setSelectionRange(prompt.length, prompt.length);
      }
    });
  }, [inputRef, setText]);

  useImperativeHandle(ref, () => ({
    focus: () => {
      requestAnimationFrame(() => inputRef.current?.focus());
    },
    prefill: fillInput,
  }), [fillInput, inputRef]);

  const hasActiveBranch = Boolean(activeStreamBranch);
  const boundWorkspaceLabel = hasActiveBranch
    ? activeStreamBranch
    : effectiveWs.kind === "repo"
      ? effectiveWs.repo.name
      : tw.workspaceLightChat;

  const placeholder = effectiveRunning
    ? tw.runningSteerPlaceholder
    : hasBoundSession
      ? tw.followupPlaceholder(activeStreamBranch || undefined)
      : tw.placeholder;

  const hasPayload = Boolean(text.trim()) || att.hasUserUploads;
  const canSend = hasPayload
    && !att.uploading
    && !sending
    && !stopping
    && (!effectiveRunning || Boolean(activeProposal));

  const nextView = nextInputView(
    nextInput,
    effectiveRunning || sending || stopping || Boolean(queue?.items.length) || hasPayload || att.uploading,
  );

  const wsTrigger = (
    <button
      type="button"
      disabled={sending || stopping || effectiveRunning || pickingDir}
      aria-label={tw.workspacePickAria}
      className={`inline-flex h-7 items-center gap-1.5 rounded-lg px-2 text-xs transition focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-default disabled:opacity-60 ${
        wsOpen ? "bg-hover text-ink" : "text-ink-2 hover:bg-hover-2 hover:text-ink"
      }`}
    >
      {pickingDir ? (
        <Loader2 className="h-3.5 w-3.5 animate-spin text-ink-3" aria-hidden="true" />
      ) : hasActiveBranch ? (
        <GitBranch className="h-3.5 w-3.5 text-emerald-600" aria-hidden="true" />
      ) : effectiveWs.kind === "repo" ? (
        effectiveWs.repo.is_git ? (
          <FolderGit2 className="h-3.5 w-3.5 text-ink-3" aria-hidden="true" />
        ) : (
          <FolderOpen className="h-3.5 w-3.5 text-ink-3" aria-hidden="true" />
        )
      ) : (
        <Folder className="h-3.5 w-3.5 text-ink-3" aria-hidden="true" />
      )}
      <span className={`max-w-[160px] truncate tracking-[-0.01em] ${hasActiveBranch ? "font-mono" : "font-normal"}`}>
        {pickingDir ? tw.pickingCustomDir : boundWorkspaceLabel}
      </span>
      {!pickingDir && effectiveWs.kind === "repo" && !hasActiveBranch && effectiveWs.repo.is_git && useWorktree && (
        <span className="rounded bg-inset px-1 py-0.5 text-2xs text-ink-3">{tw.worktreeTag}</span>
      )}
      <ChevronDown className="h-3 w-3 text-ink-3" aria-hidden="true" />
    </button>
  );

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
        <SessionNextInput view={nextView} onSend={sendSuggestion} onEdit={fillInput} />
        <ZenoComposerBox
          variant="thread"
          value={text}
          onChange={setText}
          onSubmit={(alt) => void submit(Boolean(alt))}
          onPaste={att.handlePaste}
          placeholder={placeholder}
          ariaLabel={tw.composerAria}
          disabled={sending || stopping}
          canSend={canSend}
          busy={sending}
          streaming={effectiveRunning}
          sendTooltip={att.uploading ? tw.attachUploading : effectiveRunning ? tw.queueSendTip : tw.send}
          inputRef={inputRef}
          onEscape={() => inputRef.current?.blur()}
          rightActions={
            effectiveRunning && activeProposal ? (
              <>
                <Tooltip content={stopping ? tw.stoppingTurn : tw.stopTurn}>
                  <button
                    type="button"
                    disabled={stopping || sending}
                    onClick={() => void handleStop()}
                    aria-label={tw.stopTurn}
                    className="flex size-8 shrink-0 items-center justify-center rounded-full bg-inset text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-brand/25 active:scale-[0.94] disabled:opacity-50"
                  >
                    {stopping ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" /> : <Square className="h-3.5 w-3.5 fill-current" aria-hidden="true" />}
                  </button>
                </Tooltip>
                {hasPayload && (
                  <>
                    <Tooltip content={tw.interruptAndSendTip}>
                      <button
                        type="button"
                        disabled={!canSend}
                        onClick={() => void submit(true)}
                        aria-label={tw.interruptAndSend}
                        className="inline-flex h-8 shrink-0 items-center gap-1 rounded-full bg-inset px-3 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-brand/25 active:scale-[0.96] disabled:cursor-default disabled:opacity-50"
                      >
                        <span>{tw.interruptAndSend}</span>
                      </button>
                    </Tooltip>
                    <Tooltip content={tw.queueSendTip} shortcut="Enter">
                      <button
                        type="button"
                        disabled={!canSend}
                        onClick={() => void submit(false)}
                        aria-label={tw.queueSendTip}
                        className="flex size-8 shrink-0 items-center justify-center rounded-full bg-accent text-[var(--text-on-accent)] transition hover:opacity-90 focus-visible:ring-2 focus-visible:ring-brand/25 active:scale-[0.94] disabled:cursor-default disabled:bg-hover-2 disabled:text-ink-3"
                      >
                        {sending ? <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" /> : <ArrowUp className="h-4 w-4" aria-hidden="true" />}
                      </button>
                    </Tooltip>
                  </>
                )}
              </>
            ) : undefined
          }
          topSlot={
            <>
              <SessionQueueStrip
                queue={queue}
                busyId={queueBusyId}
                resuming={resumingQueue}
                onEdit={(it) => void handleQueueRemove(it, true)}
                onRemove={(it) => void handleQueueRemove(it, false)}
                onResume={() => void handleQueueResume()}
              />
              <TodoAttachmentStrip
                domain={domain}
                items={att.attachments}
                notes={hasBoundSession ? [] : att.notes}
                picks={att.picks}
                rechecking={att.rechecking}
                disabled={sending}
                onRemove={att.removeAttachment}
                onPickCandidate={att.pickCandidate}
                onRecheckWechat={att.recheckWechat}
              />
            </>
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
                  className="flex size-7 shrink-0 items-center justify-center rounded-lg text-ink-2 transition hover:bg-hover-2 hover:text-ink focus-visible:ring-2 focus-visible:ring-brand/25 disabled:cursor-default disabled:text-ink-3 disabled:hover:bg-transparent"
                >
                  <Paperclip className="h-3.5 w-3.5" aria-hidden="true" />
                </button>
              </Tooltip>

              <Popover open={wsOpen} onOpenChange={setWsOpen}>
                {effectiveWs.kind === "repo" ? (
                  <Tooltip content={effectiveWs.repo.path}>
                    <PopoverTrigger asChild>{wsTrigger}</PopoverTrigger>
                  </Tooltip>
                ) : (
                  <PopoverTrigger asChild>{wsTrigger}</PopoverTrigger>
                )}
                <PopoverContent align="start" side="top" sideOffset={10} className="w-72 p-1">
                  <div role="menu" aria-label={tw.workspacePickAria}>
                    <div className="p-0.5">
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => {
                          setManualWs(activeBoundRepo ? { kind: "session_dir" } : null);
                          setWsOpen(false);
                        }}
                        className="flex w-full items-start justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25"
                      >
                        <span className="flex min-w-0 items-start gap-2">
                          <Folder className="mt-0.5 h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                          <span className="min-w-0">
                            <span className="block font-medium">{tw.workspaceLightChat}</span>
                            <span className="block text-xs text-stone-400">{tw.workspaceLightChatDesc}</span>
                          </span>
                        </span>
                        {effectiveWs.kind === "session_dir" && <Check className="mt-0.5 h-3.5 w-3.5 shrink-0 text-brand" aria-hidden="true" />}
                      </button>
                    </div>

                    {existingRepos.length > 0 && (
                      <div className="mt-1 border-t border-stone-100 pt-1">
                        <div className="px-2.5 py-1 text-xs font-medium text-stone-400">{tw.workspaceReposHeading}</div>
                        <div className="max-h-[min(220px,calc(var(--radix-popover-content-available-height,320px)-120px))] space-y-0.5 overflow-y-auto overscroll-contain p-0.5">
                          {existingRepos.map((r) => {
                            const selected = effectiveWs.kind === "repo" && effectiveWs.repo.path === r.path;
                            const isMatched = matchedRepo?.path === r.path;
                            return (
                              <Tooltip key={r.path} content={r.path}>
                                <button
                                  type="button"
                                  role="menuitem"
                                  onClick={() => { setManualWs({ kind: "repo", repo: r }); setUseWorktree(r.is_git); setWsOpen(false); }}
                                  className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25"
                                >
                                  <span className="flex min-w-0 items-center gap-2">
                                    <FolderGit2 className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                                    <span className="truncate font-medium">{r.name}</span>
                                  </span>
                                  <span className="flex shrink-0 items-center gap-1.5">
                                    {isMatched && (
                                      <span className="rounded bg-stone-100 px-1.5 py-0.5 text-2xs text-stone-500">{tw.workspaceMatchedTag}</span>
                                    )}
                                    {r.is_git && <span className="text-2xs text-stone-400">{tw.worktreeTag}</span>}
                                    {selected && <Check className="h-3.5 w-3.5 text-brand" aria-hidden="true" />}
                                  </span>
                                </button>
                              </Tooltip>
                            );
                          })}
                        </div>
                      </div>
                    )}

                    {visibleCustomDirs.length > 0 && (
                      <div className="mt-1 border-t border-stone-100 pt-1">
                        <div className="px-2.5 py-1 text-2xs font-medium text-stone-400">{tw.recentCustomDirs}</div>
                        <div className="max-h-40 space-y-0.5 overflow-y-auto overscroll-contain p-0.5">
                          {visibleCustomDirs.map((r) => {
                            const selected = effectiveWs.kind === "repo" && effectiveWs.repo.path === r.path;
                            const DirIcon = r.is_git ? FolderGit2 : FolderOpen;
                            return (
                              <div key={r.path} className="group flex items-center gap-0.5 rounded-lg pr-1 transition hover:bg-pill">
                                <Tooltip content={r.path}>
                                  <button
                                    type="button"
                                    role="menuitem"
                                    onClick={() => { setManualWs({ kind: "repo", repo: r }); setUseWorktree(r.is_git); setWsOpen(false); }}
                                    className="flex min-w-0 flex-1 items-center justify-between gap-2 rounded-lg py-1.5 pr-1.5 pl-2.5 text-left text-xs text-stone-700 transition group-hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25"
                                  >
                                    <span className="flex min-w-0 items-center gap-2">
                                      <DirIcon className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                                      <span className="truncate font-medium">{r.name}</span>
                                    </span>
                                    <span className="flex shrink-0 items-center gap-1.5">
                                      {r.is_git && <span className="text-2xs text-stone-400">{tw.worktreeTag}</span>}
                                      {selected && <Check className="h-3.5 w-3.5 text-brand" aria-hidden="true" />}
                                    </span>
                                  </button>
                                </Tooltip>
                                <button
                                  type="button"
                                  aria-label={tw.removeCustomDir(r.name)}
                                  onClick={(e) => { e.stopPropagation(); removeCustomDir(r.path); }}
                                  className="flex size-5 shrink-0 items-center justify-center rounded text-stone-400 opacity-0 transition hover:bg-stone-200/70 hover:text-stone-700 focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-brand/25 group-hover:opacity-100"
                                >
                                  <X className="h-3 w-3" aria-hidden="true" />
                                </button>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    )}

                    <div className="mt-1 border-t border-stone-100 p-0.5 pt-1">
                      <button
                        type="button"
                        role="menuitem"
                        disabled={pickingDir}
                        onClick={() => { setWsOpen(false); void handlePickLocalDirectory(); }}
                        className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25 disabled:opacity-50"
                      >
                        <span className="flex min-w-0 items-center gap-2">
                          <FolderPlus className="h-3.5 w-3.5 shrink-0 text-stone-400" aria-hidden="true" />
                          <span>{tw.pickCustomDir}</span>
                        </span>
                      </button>
                    </div>

                    {effectiveWs.kind === "repo" && effectiveWs.repo.is_git && (
                      <div className="mt-1 flex items-center justify-between gap-2 border-t border-stone-100 px-3 py-1.5 text-xs text-stone-600">
                        <span>{tw.useWorktreeToggle}</span>
                        <Switch checked={useWorktree} onCheckedChange={setUseWorktree} aria-label={tw.useWorktreeToggle} />
                      </div>
                    )}
                  </div>
                </PopoverContent>
              </Popover>

              <RunnerModelPicker
                variant="inline"
                runnerModels={runnerModels}
                defaultSelection={defaultSelection}
                onOpen={invalidateRunnerModelsCache}
                value={modelSel}
                onChange={pickModel}
                disabled={sending || effectiveRunning}
              />

              {extraLeftActions}
            </>
          }
        />
      </div>
    </div>
  );
});
