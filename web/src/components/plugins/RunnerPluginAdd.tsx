import { useState, type ReactNode } from "react";
import { ChevronDown, ChevronRight, FileArchive } from "lucide-react";
import { useT } from "../../i18n";
import type { ExternalRunnerConfig } from "../../types";
import { FieldError, LabeledField } from "../FormBits";
import { Button, Collapsible, Input } from "../ui";

// Mirrors backend `records::runner::valid_runner_name`: 1–48 chars of a–z, 0–9, -, _, not starting with "-".
const NAME_RE = /^[a-z0-9_][a-z0-9_-]{0,47}$/;
const EMPTY = { name: "", label: "", command: "", args: "" };

/** Adds an external runner: a plugin package (dropped anywhere on the card, or picked here) or a command typed by hand.
 *  A typed command goes into the card's draft. */
export function RunnerPluginAdd({ pickButton, onAddCommand }: {
  pickButton: ReactNode; onAddCommand: (name: string, cfg: Pick<ExternalRunnerConfig, "command" | "args" | "label">) => void;
}) {
  const t = useT().settings.coding, tp = t.runnerPlugin;
  const [manual, setManual] = useState(false);
  const [form, setForm] = useState(EMPTY);
  const [error, setError] = useState("");
  const field = (key: keyof typeof EMPTY, label: string, placeholder: string, mono = true) => (
    <LabeledField label={label}>
      <Input size="sm" value={form[key]} onChange={(e) => setForm((f) => ({ ...f, [key]: e.target.value }))} placeholder={placeholder} className={`bg-white ${mono ? "font-mono" : ""}`} />
    </LabeledField>
  );

  function add() {
    const name = form.name.trim(), command = form.command.trim(), args = form.args.trim(), label = form.label.trim();
    if (!NAME_RE.test(name) || !command) { setError(t.runnerExternalNeedFields); return; }
    onAddCommand(name, { command, ...(args ? { args: args.split(/\s+/) } : {}), ...(label ? { label } : {}) });
    setForm(EMPTY); setError(""); setManual(false);
  }

  const Chevron = manual ? ChevronDown : ChevronRight;
  return (
    <div className="space-y-2">
      <div className="flex flex-col items-center gap-1 rounded-xl border border-dashed border-stone-300 bg-stone-50/60 px-4 py-6 text-center">
        <FileArchive className="mb-1 h-6 w-6 text-stone-400" aria-hidden />
        <p className="text-sm font-medium text-stone-800">{tp.dropTitle}</p>
        <p className="mb-2 text-xs text-stone-500">{tp.dropHint}</p>
        {pickButton}
      </div>
      <button
        type="button" onClick={() => { setManual((o) => !o); setError(""); }} aria-expanded={manual}
        className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-1.5 py-1 text-xs font-medium text-stone-500 transition hover:bg-stone-100 hover:text-stone-800"
      >
        <Chevron className="h-3.5 w-3.5 text-stone-400" aria-hidden />{t.runnerManual}
      </button>
      <Collapsible open={manual}>
        <div className="space-y-2.5 px-1.5 pb-1">
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
            {field("name", t.runnerExternalName, t.runnerExternalNamePlaceholder)}
            {field("label", t.runnerExternalLabel, t.runnerExternalLabelPlaceholder, false)}
            {field("command", t.runnerExternalCommand, t.runnerExternalCommandPlaceholder)}
            {field("args", t.runnerExternalArgs, t.runnerExternalArgsPlaceholder)}
          </div>
          <FieldError message={error || null} />
          <div className="flex justify-end"><Button variant="secondary" size="xs" onClick={add}>{t.runnerExternalAddBtn}</Button></div>
        </div>
      </Collapsible>
    </div>
  );
}
