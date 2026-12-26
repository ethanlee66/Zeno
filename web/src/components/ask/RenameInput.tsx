import { useRef, useState } from "react";
import { Input } from "../ui";

/** Inline title editor: Enter or leaving the field saves, Esc cancels; a failed save keeps the text. */
export function RenameInput({ title, label, onSave, onClose }: {
  title: string; label: string; onSave: (next: string) => Promise<boolean>; onClose: () => void;
}) {
  const [value, setValue] = useState(title);
  const [saving, setSaving] = useState(false);
  const closedRef = useRef(false);
  const close = () => { closedRef.current = true; onClose(); };
  const save = async () => {
    if (saving || closedRef.current) return;
    const next = value.trim();
    if (!next || next === title) { close(); return; }
    setSaving(true);
    const ok = await onSave(next);
    setSaving(false);
    if (ok) close();
  };
  return (
    <Input
      size="sm" autoFocus value={value} readOnly={saving} aria-label={label} data-rename=""
      onFocus={(e) => e.target.select()} onChange={(e) => setValue(e.target.value)} onBlur={() => void save()}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") { e.preventDefault(); void save(); }
        else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); }
      }}
    />
  );
}
