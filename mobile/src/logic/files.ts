/** Files in chats: what the computer stores, what it accepts, and those the owner is about to send. */

import { list, obj, str, type Json } from "./model.ts";
import type { Reply } from "./results.ts";

export type FileKind = "image" | "file";
/** A file as the computer keeps it. */
export interface Attachment {
  /** Empty when it is not known; then it can only be named. */
  id: string;
  name: string;
  size: number | null;
  kind: FileKind;
  /** The chat that keeps it, when that is not the one it is shown in. */
  session?: string;
}

/** The limits of `backend/src/data/chat_attachments.rs`. */
const IMAGE_BYTES = 5 * 1024 * 1024;
const FILE_BYTES = 20 * 1024 * 1024;
const IMAGE_ENDS = ["png", "jpg", "jpeg", "webp", "gif"];
/** Pictures the computer refuses but the phone can turn into a JPEG. */
const OTHER_IMAGE_ENDS = ["heic", "heif", "avif", "bmp"];
const FILE_ENDS = new Set(
  (
    "pdf docx pptx xlsx csv tsv txt md markdown json yaml yml toml xml log ini py js ts tsx jsx rs go java kt swift " +
    "c h cpp hpp cs rb php sh sql vue html css scss"
  ).split(" "),
);
const OLD_OFFICE = ["doc", "xls", "ppt"];

const endOf = (name: string): string => /[^.]\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? "";
const sizeOf = (v: unknown): number | null => (typeof v === "number" && v >= 0 ? v : null);

export function sizeText(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function parseAttachment(raw: Json): Attachment | null {
  const id = str(raw.id);
  const name = str(raw.name) || id;
  if (!name) return null;
  // Records from before documents existed have no kind.
  const isFile = !id || str(raw.kind) === "file";
  return { id, name, size: sizeOf(raw.size), kind: isFile ? "file" : "image" };
}
export const parseAttachments = (raw: unknown): Attachment[] =>
  list(raw)
    .map((a) => parseAttachment(obj(a)))
    .filter((a) => a !== null);

/** Files a task was given. Only those kept by a chat can be fetched; the others are named. */
export const parseInputs = (raw: unknown, names: unknown[] = []): Attachment[] =>
  list(raw)
    .map(obj)
    .map((i, n): Attachment => {
      const session = str(i.session);
      const id = session && str(i.id);
      const name = str(i.name) || str(names[n]) || id;
      if (!id) return { id: "", name, size: null, kind: "file" };
      return { id, name, size: sizeOf(i.size), kind: IMAGE_ENDS.includes(endOf(id)) ? "image" : "file", session };
    })
    .filter((f) => f.name);

/** What `fetchFile` takes, or null when the file can't be fetched. */
export function attachmentPath(shownIn: string, file: { id: string | null; session?: string }): string | null {
  const session = file.session ?? shownIn;
  return session && file.id ? `/api/chat/attachments/${encodeURIComponent(session)}/${encodeURIComponent(file.id)}` : null;
}

/** A file chosen on the phone. */
export interface Picked {
  uri: string;
  name: string;
  /** MIME type, may be empty. */
  type: string;
  size: number | null;
}
export type Refusal =
  | "unsupported"
  | "oldOffice"
  | "empty"
  | "fileTooBig"
  | "gifTooBig";
/** `shrink`: has to become a smaller JPEG first. */
export type Check = { kind: FileKind; shrink: boolean } | { refused: Refusal };

function checkImage(end: string, { type, size }: Picked): Check {
  const isGif = type === "image/gif" || end === "gif";
  // As a JPEG it would stop moving.
  if (isGif) return size !== null && size > IMAGE_BYTES ? { refused: "gifTooBig" } : { kind: "image", shrink: false };
  const format = type.startsWith("image/") ? type.slice("image/".length) : end;
  const isFit = IMAGE_ENDS.includes(format) && size !== null && size <= IMAGE_BYTES;
  return { kind: "image", shrink: !isFit };
}
export function checkFile(file: Picked): Check {
  const end = endOf(file.name);
  if (file.size === 0) return { refused: "empty" };
  if (end === "svg" || file.type.startsWith("image/svg")) return { refused: "unsupported" };
  if (file.type.startsWith("image/") || [...IMAGE_ENDS, ...OTHER_IMAGE_ENDS].includes(end)) return checkImage(end, file);
  if (OLD_OFFICE.includes(end)) return { refused: "oldOffice" };
  if (!FILE_ENDS.has(end)) return { refused: "unsupported" };
  if (file.size !== null && file.size > FILE_BYTES) return { refused: "fileTooBig" };
  return { kind: "file", shrink: false };
}

/** A file in the input. */
export interface TrayItem {
  key: string;
  name: string;
  kind: FileKind;
  size: number | null;
  /** On the phone; null when it came back from the computer. */
  uri: string | null;
  state: "loading" | "ready" | "failed";
  /** Set when `ready`. */
  stored: Attachment | null;
  /** The computer's own words: why it refused the file, or what it can't read in it. */
  detail: string;
  /** Another try can help. */
  canRetry: boolean;
}
export interface TrayState {
  items: TrayItem[];
  refused: { why: Refusal; name: string } | null;
}
export interface TrayWire {
  /** To the attachments of a chat, which does not have to exist yet. */
  upload: (session: string, uri: string, name: string) => Promise<Reply>;
  /** Null when the picture can't be read. */
  shrink: (uri: string) => Promise<{ uri: string; size: number } | null>;
}

const asJpeg = (name: string): string => `${name.replace(/\.[^.]*$/, "") || "image"}.jpg`;

/** The files of the next message. They go to the computer at once; the message then only names them. */
export class Tray {
  readonly session: string;
  state: TrayState = { items: [], refused: null };
  private readonly wire: TrayWire;
  private readonly picked = new Map<string, Picked>();
  private readonly listeners = new Set<() => void>();
  private count = 0;

  constructor(session: string, wire: TrayWire) {
    this.session = session;
    this.wire = wire;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  readonly read = (): TrayState => this.state;

  add(files: Picked[]): void {
    let refused: TrayState["refused"] = null;
    const items = [...this.state.items];
    const added: TrayItem[] = [];
    for (const file of files) {
      const check = checkFile(file);
      if ("refused" in check) {
        refused ??= { why: check.refused, name: file.name };
        continue;
      }
      const item = this.item({ name: file.name, kind: check.kind, size: file.size, uri: file.uri });
      this.picked.set(item.key, file);
      items.push(item);
      added.push(item);
    }
    this.set({ items, refused });
    for (const item of added) void this.load(item.key);
  }

  /** Files of a message that did not go out, or was taken out of the line. */
  giveBack(files: Attachment[]): void {
    const has = new Set(this.state.items.map((i) => i.stored?.id));
    const items = files
      .filter((f) => f.id && !has.has(f.id))
      .map((stored) => ({ ...this.item({ ...stored, uri: null }), state: "ready" as const, stored }));
    const all = [...items, ...this.state.items];
    this.set({ items: all, refused: null });
  }

  remove(key: string): void {
    this.picked.delete(key);
    this.set({ items: this.state.items.filter((i) => i.key !== key), refused: null });
  }

  retry(key: string): void {
    this.change(key, { state: "loading", detail: "" });
    void this.load(key);
  }

  get canSend(): boolean {
    return this.state.items.every((i) => i.state === "ready");
  }

  /** What goes out with the message. */
  get files(): Attachment[] {
    return this.state.items.flatMap((i) => i.stored ?? []);
  }

  /** These went out after all. */
  drop(files: Attachment[]): void {
    const gone = new Set(files.map((f) => f.id));
    const items = this.state.items.filter((i) => !i.stored || !gone.has(i.stored.id));
    if (items.length < this.state.items.length) this.set({ ...this.state, items });
  }

  /** Hands over what goes out with the message. */
  take(): Attachment[] {
    const { files } = this;
    this.picked.clear();
    this.set({ items: [], refused: null });
    return files;
  }

  private item(from: Pick<TrayItem, "name" | "kind" | "size" | "uri">): TrayItem {
    const { name, kind, size, uri } = from;
    return { key: `f${++this.count}`, name, kind, size, uri, state: "loading", stored: null, detail: "", canRetry: false };
  }
  private set(state: TrayState): void {
    this.state = state;
    for (const listener of this.listeners) listener();
  }
  private change(key: string, patch: Partial<TrayItem>): void {
    this.set({ ...this.state, items: this.state.items.map((i) => (i.key === key ? { ...i, ...patch } : i)) });
  }

  private async load(key: string): Promise<void> {
    const file = await this.prepared(key);
    if (!file) {
      this.change(key, { state: "failed", canRetry: false });
      return;
    }
    const reply = await this.wire.upload(this.session, file.uri, file.name);
    const raw = obj(reply?.body.attachment);
    const stored = reply?.status === 200 ? parseAttachment(raw) : null;
    if (stored?.id) {
      this.change(key, { state: "ready", stored, name: stored.name, size: stored.size, detail: str(raw.note) });
      return;
    }
    // Too large, or not what it says it is; anything else may work the next time.
    const isRefused = reply?.status === 400 || reply?.status === 413;
    this.change(key, { state: "failed", detail: isRefused ? str(reply?.body.error) : "", canRetry: !isRefused });
  }

  /** The file as it goes out. A picture is made smaller only once, however often it is sent. */
  private async prepared(key: string): Promise<Picked | null> {
    const file = this.picked.get(key);
    if (!file) return null;
    const check = checkFile(file);
    if ("refused" in check || !check.shrink) return file;
    const small = await this.wire.shrink(file.uri);
    if (!small) return null;
    const next = { ...small, name: asJpeg(file.name), type: "image/jpeg" };
    if (this.picked.has(key)) this.picked.set(key, next);
    // Not every phone can show the original.
    this.change(key, { uri: small.uri, name: next.name, size: small.size });
    return next;
  }
}
