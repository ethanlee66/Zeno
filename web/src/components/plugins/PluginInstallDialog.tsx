import type { ReactNode } from "react";
import { ShieldAlert } from "lucide-react";
import { useT } from "../../i18n";
import type { PluginInspection } from "../../types";
import { useCopyFeedback } from "../../utils/common";
import { formatBytes } from "../ask/chatAttachments";
import { Button, CopyIcon, Dialog, DialogContent, DialogDescription, DialogTitle, Tooltip } from "../ui";

/** What the owner is about to install. Nothing has been stored or run before the confirm button is clicked. */
export function PluginInstallDialog({ inspection, titles, installing, onCancel, onInstall }: {
  inspection: PluginInspection; titles: { titleNew: string; titleUpgrade: string; titleReplace: string; replaces: (label: string) => string };
  installing: boolean; onCancel: () => void; onInstall: () => void;
}) {
  const t = useT(), m = t.plugins.install;
  const { copied, copy } = useCopyFeedback();
  const { package: pkg, installed } = inspection;
  const other = installed && (installed.id !== pkg.id || installed.manual) ? installed : null;
  const from = installed && !other && installed.version !== pkg.version ? installed.version : null;
  const upgrade = from !== null && pkg.version.localeCompare(from, "en", { numeric: true }) > 0;
  let title = titles.titleNew;
  if (other) title = titles.titleReplace;
  else if (upgrade) title = titles.titleUpgrade;
  const row = (label: string, value: ReactNode) => (
    <>
      <dt className="text-xs leading-5 text-stone-500">{label}</dt>
      <dd className="min-w-0 text-sm leading-5 break-words text-stone-800">{value}</dd>
    </>
  );
  return (
    <Dialog open onOpenChange={(open) => { if (!open && !installing) onCancel(); }}>
      <DialogContent className="max-w-md">
        <div className="space-y-3 p-5">
          <DialogTitle className="text-base font-semibold text-stone-900">{title}</DialogTitle>
          {other && <p className="text-sm leading-relaxed break-words text-stone-600">{titles.replaces(other.label)}</p>}
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5">
            {row(m.name, pkg.label)}
            {row(m.version, from ? `${from} → ${pkg.version}` : pkg.version)}
            {row(m.size, formatBytes(pkg.size))}
            {row("SHA-256", (
              <span className="flex items-start gap-1">
                <code className="min-w-0 flex-1 font-mono text-xs leading-5 break-all">{pkg.sha256}</code>
                <Tooltip content={copied ? m.copied : m.copySha}>
                  <Button variant="ghost" size="icon-xs" onClick={() => copy(pkg.sha256)} aria-label={m.copySha}><CopyIcon copied={copied} /></Button>
                </Tooltip>
              </span>
            ))}
          </dl>
          <div className="flex items-start gap-2 rounded-lg bg-amber-50 px-3 py-2 text-amber-800 ring-1 ring-amber-200">
            <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden />
            <DialogDescription className="text-xs leading-relaxed">{m.trust}</DialogDescription>
          </div>
          <div className="flex items-center justify-end gap-2 pt-1">
            {/* Focused first, so that a stray Enter doesn't install anything. */}
            <Button variant="secondary" size="md" autoFocus disabled={installing} onClick={onCancel}>{t.common.cancel}</Button>
            <Button variant="primary" size="md" loading={installing} onClick={onInstall}>{installing ? m.installing : upgrade ? m.upgrade : m.install}</Button>
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
