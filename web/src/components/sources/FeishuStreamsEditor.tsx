import { useState } from "react";
import { Plus, Trash2 } from "lucide-react";
import { useT } from "../../i18n";
import { FieldError } from "../FormBits";
import { Button, Input, Select, Switch, Tooltip } from "../ui";
import { parseItemErrorKey, type Item } from "./ObjectListEditor";

type Identity = "bot" | "user" | "auto";
/** Events offered by name, with the identity each one is subscribed with when first switched on. */
const KNOWN: Array<[key: string, as: Identity]> = [
  ["im.message.receive_v1", "bot"],
  ["im.message.reaction.created_v1", "bot"],
  ["minutes.minute.generated_v1", "user"],
  ["vc.note.generated_v1", "user"],
  ["task.task.update_user_access_v2", "user"],
  ["approval.task.status_changed_v4", "user"],
];
const KEY_PATTERN = /^[a-z][a-z0-9_.]{2,99}$/;
const keyOf = (it: Item) => String(it.event_key ?? "");

/** `config.streams` of a Feishu connection: switches for the known events, plus any other event by its raw key. */
export function FeishuStreamsEditor({ streams, saved, connectionOn, errorKey, errorMessage, onChange }: {
  streams: Item[]; saved: Item[]; connectionOn: boolean; errorKey: string | null; errorMessage?: string; onChange: (next: Item[]) => void;
}) {
  const m = useT().settings.sources.events;
  const [adding, setAdding] = useState<string | null>(null), [addError, setAddError] = useState("");
  const serverErr = parseItemErrorKey(errorKey, "streams");
  const known = KNOWN.map(([key, as]) => ({ key, as, index: streams.findIndex((it) => keyOf(it) === key) }));
  const others = streams.map((item, index) => ({ item, index })).filter(({ index }) => !known.some((k) => k.index === index));
  const patch = (index: number, p: Item) => onChange(streams.map((it, i) => (i === index ? { ...it, ...p } : it)));
  const remove = (index: number) => onChange(streams.filter((_, i) => i !== index));

  function toggleKnown({ key, as, index }: (typeof known)[number], on: boolean) {
    if (index < 0) onChange([...streams, { event_key: key, as, enabled: true }]);
    else if (!on && !saved.some((it) => keyOf(it) === key)) remove(index); // switched on and off again before saving
    else patch(index, { enabled: on });
  }
  function add() {
    const key = (adding ?? "").trim();
    if (!KEY_PATTERN.test(key)) { setAddError(m.keyInvalid); return; }
    const match = known.find((k) => k.key === key);
    if (match ? match.index >= 0 : streams.some((it) => keyOf(it) === key)) { setAddError(m.keyExists); return; }
    onChange([...streams, { event_key: key, as: match?.as ?? "auto", enabled: true }]);
    setAdding(null);
  }
  const rowClass = (index: number) => `px-4 py-2.5 ${serverErr && serverErr.index === index ? "bg-rose-50" : ""}`;
  const rowError = (index: number) => <FieldError message={serverErr?.index === index ? errorMessage : null} className="mt-1" />;
  const identityLabel = (as: unknown) => m.identity[as as Identity] ?? String(as ?? "");

  return (
    <section data-feishu-streams className={`overflow-hidden rounded-xl border bg-white ${errorKey?.startsWith("streams") ? "border-rose-300 ring-2 ring-rose-100" : "border-stone-200/90"}`}>
      <div className="px-4 py-3">
        <h4 className="text-xs font-medium text-stone-600">{m.title}</h4>
        <p className="mt-1 text-xs leading-relaxed text-stone-500">{m.hint}</p>
        {!connectionOn && <p className="mt-1 text-xs text-amber-700">{m.paused}</p>}
        {errorKey === "streams" && <FieldError message={errorMessage} className="mt-1" />}
      </div>
      <ul className="divide-y divide-stone-100 border-t border-stone-100">
        {known.map((k) => {
          const item = streams[k.index] as Item | undefined, name = m.names[k.key] ?? k.key;
          return (
            <li key={k.key} className={rowClass(k.index)}>
              <div className="flex items-center justify-between gap-3">
                <div className="min-w-0">
                  <div className="text-sm text-stone-900">{name}</div>
                  <div className="truncate text-xs text-stone-500" title={k.key}>{identityLabel(item?.as ?? k.as)} · <span className="font-mono">{k.key}</span></div>
                </div>
                <Switch checked={item?.enabled === true} onCheckedChange={(on) => toggleKnown(k, on)} aria-label={name} />
              </div>
              {item && rowError(k.index)}
            </li>
          );
        })}
        {others.map(({ item, index }) => (
          <li key={`${index}:${keyOf(item)}`} className={rowClass(index)}>
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
              <span className="min-w-0 flex-[1_1_12rem] truncate font-mono text-xs text-stone-900" title={keyOf(item)}>{keyOf(item)}</span>
              <div className="ml-auto flex shrink-0 items-center gap-2">
                <Select value={String(item.as ?? "auto")} onValueChange={(as) => patch(index, { as })} aria-label={m.identityAria(keyOf(item))}
                  options={(["bot", "user", "auto"] as const).map((as) => ({ value: as, label: m.identity[as] }))} />
                <Switch checked={item.enabled === true} onCheckedChange={(enabled) => patch(index, { enabled })} aria-label={keyOf(item)} />
                <Tooltip content={m.remove}><Button variant="danger-ghost" size="icon-xs" onClick={() => remove(index)} aria-label={m.removeAria(keyOf(item))}><Trash2 className="h-3.5 w-3.5" /></Button></Tooltip>
              </div>
            </div>
            {rowError(index)}
          </li>
        ))}
      </ul>
      <div className="border-t border-stone-100 px-4 py-2.5">
        {adding === null ? <Button variant="soft" size="xs" onClick={() => { setAdding(""); setAddError(""); }}><Plus className="h-3 w-3" />{m.add}</Button> : (
          <>
            <div className="flex flex-wrap items-center gap-1.5">
              <Input size="sm" autoFocus className="min-w-0 flex-[1_1_12rem] font-mono" value={adding} placeholder="drive.file.edit_v1" aria-label={m.keyLabel} error={!!addError} aria-invalid={!!addError || undefined}
                onChange={(e) => { setAdding(e.target.value); setAddError(""); }} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); add(); } }} />
              <Button variant="secondary" size="sm" onClick={add}>{m.addConfirm}</Button>
              <Button variant="ghost" size="sm" onClick={() => setAdding(null)}>{m.cancel}</Button>
            </div>
            <FieldError message={addError} className="mt-1" />
          </>
        )}
      </div>
    </section>
  );
}
