import { Check, ExternalLink, FileDiff, X } from "lucide-react";
import { useDomains } from "../../domains";
import { useT } from "../../i18n";
import type { MemoryProposal } from "../../memoryTypes";
import { openObsidianUri } from "../../notesApi";
import { Badge, Button } from "../ui";

interface NoteEditPayloadShape {
  path?: string;
  mode?: string;
  diff?: string;
  obsidian_uri?: string;
}

interface NoteEditProposalCardProps {
  proposal: MemoryProposal;
  busy: boolean;
  onApprove: () => void;
  onReject: () => void;
}

function readPayload(p: MemoryProposal): NoteEditPayloadShape {
  const first = p.ops?.[0]?.payload as unknown;
  if (first && typeof first === "object") return first as NoteEditPayloadShape;
  return { path: p.section_or_skill, mode: p.target, diff: p.content };
}

/** Renders one pending or handled Obsidian `note_edit` proposal with unified diff preview and approve/reject actions. */
export function NoteEditProposalCard({ proposal: p, busy, onApprove, onReject }: NoteEditProposalCardProps) {
  const domains = useDomains();
  const tn = useT().notes.proposal;
  const te = useT().evolution;
  const payload = readPayload(p);
  const diffText = payload.diff || p.content || "";
  const isPending = p.status === "pending_approval";
  const modeLabel = (payload.mode || p.target) === "append" ? tn.modeAppend : tn.modeReplace;

  return (
    <div className="space-y-2.5 rounded-xl border border-stone-200/90 bg-white p-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <FileDiff className="h-3.5 w-3.5 shrink-0 text-stone-500" aria-hidden="true" />
          <Badge tone="neutral">{tn.badge}</Badge>
          <Badge tone="neutral">{domains.labelOf(p.scope)}</Badge>
          <Badge tone="neutral">{modeLabel}</Badge>
          {p.status === "approved" && <Badge tone="success">{te.applied}</Badge>}
          {p.status === "rejected" && <Badge tone="neutral">{te.rejectedBadge}</Badge>}
          <span className="truncate text-sm font-semibold text-stone-900">{p.title}</span>
        </div>
        {payload.obsidian_uri && (
          <Button variant="ghost" size="xs" onClick={() => openObsidianUri(payload.obsidian_uri)}>
            <ExternalLink className="h-3 w-3" aria-hidden="true" />
            {tn.openObsidian}
          </Button>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-2 font-mono text-xs text-stone-500">
        <span>{payload.path || p.section_or_skill}</span>
      </div>

      {p.reason && <p className="text-xs leading-relaxed text-stone-600">{p.reason}</p>}
      {p.ops?.[0]?.note && <p className="text-xs text-amber-700">{p.ops[0].note}</p>}

      {diffText && (
        <pre className="max-h-64 overflow-auto rounded-lg border border-stone-200/80 bg-stone-50/70 p-2.5 font-mono text-xs leading-relaxed">
          {diffText.split("\n").map((line, i) => {
            const cls =
              line.startsWith("+") && !line.startsWith("+++")
                ? "block bg-emerald-50/90 text-emerald-900"
                : line.startsWith("-") && !line.startsWith("---")
                  ? "block bg-rose-50/90 text-rose-900"
                  : line.startsWith("@@") || line.startsWith("---") || line.startsWith("+++")
                    ? "block text-stone-400"
                    : "block text-stone-700";
            return <span key={i} className={cls}>{line || " "}</span>;
          })}
        </pre>
      )}

      {isPending && (
        <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
          <span className="text-xs text-stone-400">{tn.backupHint}</span>
          <div className="flex items-center gap-2">
            <Button variant="secondary" size="xs" disabled={busy} onClick={onReject}>
              <X className="h-3 w-3" aria-hidden="true" />
              {te.reject}
            </Button>
            <Button variant="primary" size="xs" loading={busy} onClick={onApprove}>
              <Check className="h-3 w-3" aria-hidden="true" />
              {te.approve}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}
