import { useCallback, useId, useRef, useState, type ReactNode } from "react";
import { Pencil, PlugZap, Plus, X } from "lucide-react";
import { testSourceCollector, testSourceConnection, type SourceDiscovery } from "../../api";
import { DOM_CLS, domStyle, type DomainRegistry } from "../../domains";
import { useT } from "../../i18n";
import type { CollectorField, CollectorSchemaEntry, DomainId } from "../../types";
import { errMsg } from "../../utils/common";
import { FieldError, StatusDot } from "../FormBits";
import { SourceIcon, isKnownSourceIcon } from "../SourceIcon";
import { CollectorBlock, collectorChipInfo, scopeSummary } from "../sources/CollectorBlock";
import { Badge, Button, Dialog, DialogContent, DialogDescription, DialogTitle, Input, Popover, PopoverContent, PopoverTrigger, Select, Switch, Tooltip } from "../ui";
import type { SaveError } from "./ConfigDraftProvider";
import { ErrorAlert, LabelRow } from "./formBits";
import type { ConnectionDraft } from "./model";

export interface WorkspaceOption { value: DomainId; label: string; disabled?: boolean; }

/** `工作区：[…]` picker in the connection dialog, only when there are several workspaces. */
export function WorkspaceSelect({ value, options, registry, onChange, ariaLabel }: {
  value: DomainId; options: WorkspaceOption[]; registry: DomainRegistry; onChange: (ws: DomainId) => void; ariaLabel: string;
}) {
  const t = useT().settings.sources;
  const color = registry.byId[value]?.color;
  return (
    <span className="inline-flex items-center gap-1.5 text-xs text-stone-500" style={color ? domStyle(color) : undefined}>
      <span className={`h-1.5 w-1.5 rounded-full ${DOM_CLS.dot}`} aria-hidden="true" />
      <span>{t.workspace}</span>
      <Select value={value} onValueChange={(v) => onChange(v as DomainId)} aria-label={ariaLabel} triggerClassName="h-7 min-w-[7rem]"
        options={options.map((o) => ({ value: o.value, label: o.label, disabled: o.disabled, description: o.disabled ? t.workspaceTaken : undefined }))} />
    </span>
  );
}

const MENU_ITEM = "flex w-full items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-left text-sm font-medium text-stone-700 transition hover:bg-stone-100 hover:text-stone-950";

/** Extra entry of the add menu (WeChat / Obsidian jump to their card instead of adding a connection). */
export const AddSourceMenuItem = ({ onClick, children }: { onClick: () => void; children: ReactNode }) => (
  <button type="button" onClick={onClick} className={MENU_ITEM}>{children}</button>
);

/** "Add source" button + menu; single-instance kinds disable once full, multi-instance kinds show their existing count. */
export function AddSourceMenu({ open, onOpenChange, kinds, schema, canAdd, addedCount, onAdd, disabled, children }: {
  open: boolean; onOpenChange: (open: boolean) => void; kinds: string[]; schema: Record<string, CollectorSchemaEntry>;
  canAdd: (kind: string) => boolean; addedCount: (kind: string) => number; onAdd: (kind: string) => void; disabled: boolean; children?: ReactNode;
}) {
  const t = useT().settings.sources;
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverTrigger asChild>
        <Button variant="primary" size="sm" disabled={disabled}><Plus className="h-3.5 w-3.5" />{t.add}</Button>
      </PopoverTrigger>
      <PopoverContent align="end" className="w-56 p-1.5">
        <div className="px-2.5 py-1 text-xs font-medium text-stone-400">{t.addPick}</div>
        <div className="space-y-0.5">
          {kinds.map((kind) => {
            const ok = canAdd(kind);
            const count = addedCount(kind);
            return (
              <button key={kind} type="button" disabled={!ok} onClick={() => onAdd(kind)}
                className={`${MENU_ITEM} justify-between disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:bg-transparent`}>
                <span className="flex items-center gap-1.5">
                  {isKnownSourceIcon(kind) ? <SourceIcon source={kind} size={14} /> : <Plus className="h-3.5 w-3.5 text-stone-400" />}
                  <span>{schema[kind]?.label || kind}</span>
                  {kind === "dingtalk" && <Badge tone="warn">Beta</Badge>}
                </span>
                {!ok ? <span className="text-xs font-normal text-stone-400">{t.added}</span>
                  : count > 0 ? <span className="text-xs font-normal text-stone-400">{t.addedCount(count)}</span>
                    : kind === "mail" ? <span className="text-2xs font-normal text-stone-400">IMAP / EWS</span> : null}
              </button>
            );
          })}
          {children}
        </div>
      </PopoverContent>
    </Popover>
  );
}

function connectionSummary(c: ConnectionDraft, entry: CollectorSchemaEntry | undefined): string {
  if (c.kind === "mail") {
    const info = collectorChipInfo(c.kind, entry, c.config);
    return [info.label !== (entry?.label ?? c.kind) ? info.label.split(" · ").slice(1).join(" · ") : "", info.meta?.replace(/^·\s*/, "") ?? ""].filter(Boolean).join(" · ");
  }
  const scopeFields: CollectorField[] = (entry?.fields ?? []).filter((f) => f.key !== "enabled" && f.type !== "object_list" && !f.advanced && f.section === "scope");
  const profile = typeof c.config.profile === "string" ? c.config.profile.trim() : "";
  return [profile, scopeSummary(c.kind, c.config, scopeFields)].filter(Boolean).join(" · ");
}

export function ConnectionCard({ conn, entry, isNew, isDirty, hasError, onToggle, onEdit }: {
  conn: ConnectionDraft; entry: CollectorSchemaEntry | undefined; isNew: boolean; isDirty: boolean; hasError: boolean;
  onToggle: (on: boolean) => void; onEdit: () => void;
}) {
  const t = useT().settings.sources, tc = useT().settings.domains.collector;
  const [testing, setTesting] = useState(false), [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const enabled = conn.config.enabled !== false;
  const label = conn.label || entry?.label || conn.kind;
  async function runTest() {
    setTesting(true); setResult(null);
    try { setResult({ ok: true, text: (await (isNew || isDirty ? testSourceCollector(conn.kind, conn.config, conn.primary) : testSourceConnection(conn.id))).message || tc.testOk }); }
    catch (err) { setResult({ ok: false, text: errMsg(err, tc.testFailed) }); }
    finally { setTesting(false); }
  }
  return (
    <div
      data-connection-card={conn.id}
      onClick={(e) => { if (!(e.target as HTMLElement).closest("button, input, a, [role='button'], [role='combobox'], [role='switch']")) onEdit(); }}
      className={`flex cursor-pointer flex-wrap items-start justify-between gap-3 rounded-xl border bg-white px-4 py-3 transition-colors ${hasError ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90 hover:border-stone-300 hover:bg-stone-50/40"}`}
    >
      <div className="flex min-w-0 flex-[1_1_12rem] items-start gap-3">
        <span className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-stone-50 ring-1 ring-stone-200/80">
          {isKnownSourceIcon(conn.kind) ? <SourceIcon source={conn.kind} size={16} /> : <PlugZap className="h-4 w-4 text-stone-400" />}
        </span>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-sm font-semibold text-stone-900">{label}</span>
            {conn.kind === "dingtalk" && <Badge tone="warn">Beta</Badge>}
            {isNew && <Badge tone="indigo">{t.isNew}</Badge>}
            {!isNew && isDirty && <Badge tone="warn">{t.unsaved}</Badge>}
            {!enabled && <Badge tone="neutral">{tc.disabled}</Badge>}
          </div>
          <div className="truncate text-xs text-stone-500">{connectionSummary(conn, entry) || entry?.label || conn.kind}</div>
          {result && <div className={`text-xs ${result.ok ? "text-emerald-700" : "text-rose-600"}`}>{result.text}</div>}
        </div>
      </div>
      <div className="flex shrink-0 flex-wrap items-center gap-1.5">
        {conn.kind !== "mail" && (
          <Button variant="secondary" size="xs" disabled={testing || !enabled} onClick={() => void runTest()}>
            <PlugZap className={`h-3 w-3 ${testing ? "animate-pulse" : ""}`} />{testing ? tc.testing : tc.testConnection}
          </Button>
        )}
        <Switch checked={enabled} onCheckedChange={onToggle} label={enabled ? tc.enabled : tc.disabled} />
        <Button variant="secondary" size="xs" onClick={onEdit}><Pencil className="h-3 w-3" />{t.edit}</Button>
      </div>
    </div>
  );
}

export function ConnectionEditDialog({ conn, saved, entry, isNew, isUntouchedNew = false, isDirty, anyDirty, saving, discovery, onRefreshDiscovery, error, workspaceSelect, onChange, onRemove, onSave, onClose }: {
  conn: ConnectionDraft; saved?: ConnectionDraft; entry: CollectorSchemaEntry | undefined; isNew: boolean; isUntouchedNew?: boolean; isDirty: boolean; anyDirty: boolean; saving: boolean;
  discovery: SourceDiscovery | null; onRefreshDiscovery: () => void; error: SaveError | null; workspaceSelect?: ReactNode;
  onChange: (next: ConnectionDraft) => void; onRemove: () => void; onSave: () => Promise<void>; onClose: () => void;
}) {
  const allT = useT();
  const t = allT.settings.sources, tg = allT.settings.domains.dialog;
  const labelId = useId();
  const preSaveRef = useRef<(() => Promise<boolean>) | null>(null);
  const registerPreSave = useCallback((fn: (() => Promise<boolean>) | null) => { preSaveRef.current = fn; }, []);
  const label = conn.label || entry?.label || conn.kind;
  const field = error?.field ?? "";
  // A save error that names no part of the draft (e.g. the stored file is refused) shows only as the alert below.
  const errorKey = !error?.connectionId ? null : field.startsWith("config.") ? field.slice(7) : field === "label" || field === "workspace" ? null : "*";
  const handleSave = async () => {
    if (preSaveRef.current && !(await preSaveRef.current())) return;
    await onSave();
  };
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent overlayClassName="z-[60]" className="z-[60] flex min-h-[min(420px,78vh)] max-h-[min(84vh,720px)] w-[calc(100vw-2rem)] max-w-3xl flex-col" aria-label={t.dialog.aria(label)}>
        <div data-connection-dialog={conn.id} className="flex min-h-0 flex-1 flex-col">
          <div className="flex shrink-0 flex-wrap items-center justify-between gap-3 border-b border-stone-100 px-5 py-3">
            <div className="flex min-w-0 flex-1 items-center gap-2.5">
              {isKnownSourceIcon(conn.kind) ? <SourceIcon source={conn.kind} size={18} /> : <PlugZap className="h-4 w-4 text-stone-400" />}
              <DialogTitle className="truncate text-base font-semibold text-stone-900">{label}</DialogTitle>
              <DialogDescription className="sr-only">{t.dialog.description}</DialogDescription>
              {isNew && <Badge tone="indigo">{t.isNew}</Badge>}
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <fieldset disabled={saving} className="m-0 flex min-w-0 border-0 p-0">{workspaceSelect}</fieldset>
              <Tooltip content={tg.close} shortcut="Esc"><Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={t.dialog.closeAria}><X className="h-4 w-4" /></Button></Tooltip>
            </div>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto bg-stone-50/45 px-5 py-4">
            {/* Frozen while a save is in flight: the reply replaces the draft. */}
            <fieldset disabled={saving} className="m-0 min-w-0 space-y-4 border-0 p-0">
            <div className="max-w-sm">
              <LabelRow htmlFor={labelId} label={t.dialog.label} />
              <Input id={labelId} size="sm" value={conn.label} placeholder={entry?.label ?? conn.kind} error={field === "label"} aria-invalid={field === "label" || undefined}
                onChange={(e) => onChange({ ...conn, label: e.target.value })} />
              <FieldError message={field === "label" ? error?.message : null} className="mt-1" />
            </div>
            {entry ? (
              <CollectorBlock
                key={conn.id} type={conn.kind} domainId={conn.workspace} connectionId={conn.id} primary={conn.primary} testConnectionId={isNew || isDirty ? undefined : conn.id}
                schema={entry} value={conn.config} savedValue={saved?.config} discovery={discovery} onRefreshDiscovery={onRefreshDiscovery}
                onRegisterPreSave={conn.kind === "mail" ? registerPreSave : undefined} errorKey={errorKey} errorMessage={error?.message}
                onChange={(v) => { if (v === undefined) onRemove(); else onChange({ ...conn, config: v }); }}
              />
            ) : <div className="rounded-xl border border-stone-200/90 bg-white px-4 py-3 text-xs text-stone-500">{tg.unknownCollector(<span className="font-mono text-stone-700">{conn.kind}</span>)}</div>}
            </fieldset>
          </div>
          <div className="shrink-0 border-t border-stone-100 bg-white px-5 py-3">
            {error && <ErrorAlert className="mb-2.5">{error.message}</ErrorAlert>}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs text-stone-500">
                {isUntouchedNew ? <span className="text-stone-400">{t.dialog.untouchedNew}</span>
                  : isDirty ? <span className="inline-flex items-center gap-1.5 font-medium text-amber-700"><StatusDot warn />{t.dialog.thisDirty}</span>
                    : anyDirty ? <span className="inline-flex items-center gap-1.5 text-amber-700"><span className="h-1.5 w-1.5 rounded-full bg-amber-400" />{t.dialog.otherDirty}</span> : null}
              </span>
              <div className="flex items-center gap-1.5">
                <Button variant={anyDirty ? "secondary" : "primary"} size="sm" onClick={onClose}>{isUntouchedNew ? allT.common.cancel : anyDirty ? tg.closeDraft : tg.done}</Button>
                {anyDirty && <Button variant="primary" size="sm" loading={saving} onClick={() => void handleSave()}>{saving ? tg.saving : tg.saveChanges}</Button>}
              </div>
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
