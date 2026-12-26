import type { DomainId, FilePreviewTarget, TaskDeliveryFile, TaskInputRef } from "../types";

export interface FilePreviewItem {
  key: string;
  name: string;
  size: number;
  badge?: string;
  isImage?: boolean;
  /** Local object URL available immediately for freshly dropped/pasted images (even while uploading). */
  localPreviewUrl?: string;
  /** Local File reference available for freshly dropped/pasted files before upload settles. */
  localFile?: File;
  /** Backend target descriptor once persisted on disk. */
  target?: FilePreviewTarget;
}

export interface FilePreviewOpenPayload {
  items: FilePreviewItem[];
  index: number;
}

type Listener = (payload: FilePreviewOpenPayload) => void;
const listeners = new Set<Listener>();
let pendingOpen: FilePreviewOpenPayload | null = null;

export const filePreviewBus = {
  open(payload: FilePreviewOpenPayload) {
    if (!payload.items.length) return;
    const clamped = Math.max(0, Math.min(payload.index, payload.items.length - 1));
    const safe = { items: payload.items, index: clamped };
    pendingOpen = safe;
    for (const fn of Array.from(listeners)) fn(safe);
  },
  consumePending(): FilePreviewOpenPayload | null {
    const next = pendingOpen;
    pendingOpen = null;
    return next;
  },
  subscribe(fn: Listener): () => void {
    listeners.add(fn);
    return () => {
      listeners.delete(fn);
    };
  },
};

export function targetFromTaskInput(domain: DomainId | undefined, input: TaskInputRef): FilePreviewTarget | undefined {
  if (input.kind === "source_attachment" && input.source_id && input.attachment_id) {
    const dom = input.source_domain || domain;
    if (!dom) return undefined;
    return {
      kind: "source_attachment",
      domain: dom,
      source_id: input.source_id,
      attachment_id: input.attachment_id,
    };
  }
  if (input.kind === "chat_attachment" && input.session && input.id) {
    return {
      kind: "chat_attachment",
      session: input.session,
      id: input.id,
    };
  }
  if (input.kind === "group_deliverable" && input.proposal && typeof input.index === "number") {
    const dom = input.source_domain || domain;
    if (!dom) return undefined;
    return {
      kind: "deliverable",
      domain: dom,
      proposal_id: input.proposal,
      index: input.index,
    };
  }
  return undefined;
}

export function previewItemsFromTaskInputs(
  domain: DomainId | undefined,
  inputs: TaskInputRef[],
  badgeFor?: (inp: TaskInputRef) => string | undefined,
): FilePreviewItem[] {
  const out: FilePreviewItem[] = [];
  for (const inp of inputs) {
    const target = targetFromTaskInput(domain, inp);
    if (!target && inp.kind !== "local_file") continue;
    out.push({
      key: `${inp.kind}:${inp.source_id ?? inp.session ?? inp.proposal ?? ""}:${inp.attachment_id ?? inp.id ?? inp.index ?? inp.path ?? inp.name}`,
      name: inp.name,
      size: inp.size,
      badge: badgeFor?.(inp),
      target,
    });
  }
  return out;
}

export function previewItemsFromDeliverables(
  domain: DomainId,
  proposalId: string,
  files: TaskDeliveryFile[],
): FilePreviewItem[] {
  return files
    .filter((f) => f.stored)
    .map((f) => ({
      key: `deliverable:${domain}:${proposalId}:${f.index}`,
      name: f.name,
      size: f.size,
      target: {
        kind: "deliverable",
        domain,
        proposal_id: proposalId,
        index: f.index,
      },
    }));
}
