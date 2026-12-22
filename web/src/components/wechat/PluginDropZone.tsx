import { useRef, useState, type DragEvent, type ReactNode } from "react";
import { FileArchive } from "lucide-react";
import { tr, useT } from "../../i18n";
import { Button } from "../ui";

const MAX_BYTES = 64 * 1024 * 1024;

const isFolder = (item: DataTransferItem) => item.kind === "file" && item.webkitGetAsEntry()?.isDirectory === true;

/** Why these files can't be a plugin package, or null. */
function packageProblem(files: File[], folder: boolean): string | null {
  const t = tr().wechat.plugin.drop;
  if (files.length > 1) return t.multiple;
  if (folder) return t.folder;
  if (!/\.zip$/i.test(files[0].name)) return t.notZip;
  return files[0].size > MAX_BYTES ? t.tooBig : null;
}

/** Takes one plugin package by drop (anywhere on `children`) or file picker. Without `children` it is the empty state. */
export function PluginDropZone({ busy, onFile, onProblem, children }: {
  busy: boolean; onFile: (file: File) => void; onProblem: (message: string) => void;
  children?: (pickButton: ReactNode) => ReactNode;
}) {
  const t = useT().wechat.plugin.drop;
  const [dragging, setDragging] = useState(false);
  const depth = useRef(0);
  const input = useRef<HTMLInputElement>(null);

  const take = (files: File[], folder = false) => {
    if (busy || files.length === 0) return;
    const problem = packageProblem(files, folder);
    if (problem) onProblem(problem); else onFile(files[0]);
  };
  const hasFiles = (e: DragEvent) => e.dataTransfer.types.includes("Files");
  const dropHandlers = {
    onDragEnter: (e: DragEvent) => { if (!hasFiles(e)) return; e.preventDefault(); depth.current += 1; setDragging(true); },
    onDragOver: (e: DragEvent) => { if (!hasFiles(e)) return; e.preventDefault(); e.dataTransfer.dropEffect = busy ? "none" : "copy"; },
    onDragLeave: (e: DragEvent) => { if (!hasFiles(e)) return; depth.current = Math.max(0, depth.current - 1); if (!depth.current) setDragging(false); },
    onDrop: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      depth.current = 0; setDragging(false);
      take(Array.from(e.dataTransfer.files), Array.from(e.dataTransfer.items).some(isFolder));
    },
  };
  const pickButton = <Button variant="secondary" size="xs" loading={busy} onClick={() => input.current?.click()}>{busy ? t.inspecting : t.pick}</Button>;

  return (
    <div className="relative" {...dropHandlers}>
      <input ref={input} type="file" accept=".zip" hidden onChange={(e) => { take(Array.from(e.target.files ?? [])); e.target.value = ""; }} />
      {children ? children(pickButton) : (
        <div className="flex flex-col items-center gap-1 rounded-xl border border-dashed border-stone-300 bg-stone-50/60 px-4 py-8 text-center">
          <FileArchive className="mb-1 h-6 w-6 text-stone-400" aria-hidden />
          <p className="text-sm font-medium text-stone-800">{t.title}</p>
          <p className="mb-2 text-xs text-stone-500">{t.hint}</p>
          {pickButton}
        </div>
      )}
      {dragging && !busy && (
        <div aria-hidden="true" className="zeno-animate-fade pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-xl border-2 border-dashed border-amber-400/80 bg-amber-50/90 backdrop-blur-xs">
          <span className="inline-flex items-center gap-2 text-sm font-medium text-accent-ink"><FileArchive className="h-4 w-4" />{t.release}</span>
        </div>
      )}
    </div>
  );
}
