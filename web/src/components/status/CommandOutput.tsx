import { X } from "lucide-react";
import { useT } from "../../i18n";
import { useCopyFeedback } from "../../utils/common";
import { CopyIcon } from "../ui";

export interface CmdOutput { title: string; text: string; }

/** Terminal box with the output of a manually started command. */
export function CommandOutput({ output, onClose }: { output: CmdOutput; onClose: () => void }) {
  const ts = useT().settings.status;
  const { copied, copy } = useCopyFeedback(1500);
  return (
    <div className="zeno-terminal overflow-hidden rounded-xl border">
      <div className="zeno-terminal-bar flex items-center justify-between border-b px-3.5 py-2 text-xs">
        <span className="zeno-terminal-title font-medium">{output.title}</span>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => copy(output.text)}
            className="zeno-terminal-btn inline-flex cursor-pointer items-center gap-1 rounded px-2 py-0.5 transition"
          >
            <CopyIcon copied={copied} className="h-3 w-3" checkClassName="text-emerald-400" />
            {copied ? ts.copied : ts.copy}
          </button>
          <button
            type="button"
            onClick={onClose}
            aria-label={ts.closeOutput}
            className="zeno-terminal-btn cursor-pointer rounded p-1 transition"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
      <pre className="max-h-40 overflow-auto p-3.5 font-mono text-xs leading-relaxed text-emerald-300">{output.text}</pre>
    </div>
  );
}
