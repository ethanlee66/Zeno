import { useT } from "../../i18n";
import { useCopyFeedback } from "../../utils/common";
import { Button, CopyIcon, Tooltip } from "../ui";

/** A command to paste into a terminal, with a copy button. */
export function CommandLine({ command }: { command: string }) {
  const tt = useT().settings.remote.tailscale;
  const { copied, copy } = useCopyFeedback();
  return (
    <div className="flex items-center gap-2 rounded-lg border border-border-subtle bg-subtle py-1 pr-1 pl-3">
      <code className="min-w-0 flex-1 font-mono text-xs break-all text-stone-800">{command}</code>
      <Tooltip content={copied ? tt.copied : tt.copy}>
        <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={tt.copy}><CopyIcon copied={copied} /></Button>
      </Tooltip>
    </div>
  );
}
