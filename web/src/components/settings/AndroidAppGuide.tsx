import { useState } from "react";
import { ChevronDown, Download, ExternalLink } from "lucide-react";
import { useT } from "../../i18n";
import { Button, Collapsible } from "../ui";
import { CommandLine } from "./CommandLine";

/** Where to get the phone app. Without a release to link to, only the way to build it is left. */
export function AndroidAppGuide({ releaseUrl }: { releaseUrl?: string }) {
  const ta = useT().settings.remote.apk;
  const [buildOpen, setBuildOpen] = useState(false);
  return (
    <div className="space-y-2.5 rounded-lg border border-border-subtle bg-subtle/60 p-3">
      <div className="space-y-0.5">
        <p className="text-xs font-medium text-stone-900">{ta.title}</p>
        <p className="text-xs leading-relaxed text-stone-600">{ta.desc}</p>
      </div>
      {releaseUrl && (
        <div className="flex flex-wrap items-center gap-2">
          <a
            href={releaseUrl} target="_blank" rel="noopener noreferrer"
            className="inline-flex h-7 items-center gap-1.5 rounded-md border border-border-default bg-white px-2.5 text-xs font-medium text-stone-800 transition-colors hover:bg-stone-50"
          >
            <Download className="h-3 w-3" aria-hidden="true" />{ta.download}<ExternalLink className="h-3 w-3 text-stone-400" aria-hidden="true" />
          </a>
          <Button variant="ghost" size="xs" aria-expanded={buildOpen} onClick={() => setBuildOpen((v) => !v)}>
            <ChevronDown className={`h-3 w-3 transition-transform ${buildOpen ? "rotate-180" : ""}`} />{ta.offlineToggle}
          </Button>
        </div>
      )}
      <Collapsible open={buildOpen || !releaseUrl}>
        <div className="space-y-1.5">
          <p className="text-xs leading-relaxed text-stone-500">{ta.offlineHint}</p>
          <CommandLine command={ta.buildCommand} />
        </div>
      </Collapsible>
    </div>
  );
}
