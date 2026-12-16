import { get, post } from "./api";

export interface DomainNotesConfig {
  enabled: boolean;
  root_dir: string;
  vault_name: string;
  inbox_subdir: string;
  exclude_dirs: string[];
  index_for_search: boolean;
  allow_ai_write: boolean;
  export_memory_view: boolean;
}

export interface NotesConfig {
  version: number;
  domains: Record<string, DomainNotesConfig>;
}

export interface DomainNotesStatus {
  enabled: boolean;
  exists: boolean;
  note_count: number;
  effective_vault_name: string | null;
  last_memory_export_at: string | null;
}

export interface DiscoveredVault {
  name: string;
  path: string;
}

export interface NotesConfigResponse {
  ok: boolean;
  config: NotesConfig;
  status: Record<string, DomainNotesStatus>;
  discovered_vaults?: DiscoveredVault[];
  export_warnings?: string[];
  error?: string;
}

export interface NoteListItem {
  domain: string;
  rel_path: string;
  abs_path: string;
  title: string;
  tags: string[];
  size: number;
  modified_at: string;
  modified_sec: number;
  obsidian_uri?: string;
}

export interface NoteListResponse {
  ok: boolean;
  domain: string;
  count: number;
  notes: NoteListItem[];
}

export interface SaveNoteRequest {
  domain: string;
  title?: string;
  content?: string;
  subdir?: string;
  tags?: string[];
  source_kind?: string;
  todo_id?: string;
  source_ids?: string[];
  proposal_id?: string;
  include_files?: boolean;
}

export interface SaveNoteResponse {
  ok: boolean;
  domain: string;
  path: string;
  abs_path: string;
  title: string;
  obsidian_uri?: string;
  extra_saved?: Array<{ path: string; obsidian_uri?: string }>;
  warnings?: string[];
  error?: string;
}

export interface ExportMemoryResponse {
  ok: boolean;
  exported: Array<{ domain: string; files_written: number; files_removed: number; exported_at: string }>;
  errors?: string[];
}

export const DEFAULT_DOMAIN_NOTES: DomainNotesConfig = {
  enabled: false,
  root_dir: "",
  vault_name: "",
  inbox_subdir: "Inbox/Zeno",
  exclude_dirs: [".obsidian", ".trash", "Templates", "Attachments"],
  index_for_search: true,
  allow_ai_write: true,
  export_memory_view: false,
};

export const fetchNotesConfig = () => get<NotesConfigResponse>("/api/notes/config", undefined, "notesConfig");
export const saveNotesConfig = (config: NotesConfig) => post<NotesConfigResponse>("/api/notes/config", { config }, "saveNotesConfig");
export const listDomainNotes = (domain: string, q?: string, limit = 50) =>
  get<NoteListResponse>("/api/notes/list", { domain, q: q || undefined, limit }, "notesList");
export const saveNoteToObsidian = (req: SaveNoteRequest) => post<SaveNoteResponse>("/api/notes/save", req, "saveNote");
export const exportNotesMemoryView = (domain?: string) =>
  post<ExportMemoryResponse>("/api/notes/export-memory", { domain: domain || undefined }, "exportNotesMemory");

export interface PickDirectoryResponse {
  ok: boolean;
  canceled?: boolean;
  path?: string;
  error?: string;
}

/** Opens a native OS folder picker (Electron IPC when available, else backend OS picker). */
export async function pickLocalDirectory(prompt?: string, defaultPath?: string): Promise<PickDirectoryResponse> {
  const bridge = typeof window !== "undefined" ? window.zenoDesktop : undefined;
  if (bridge?.pickDirectory) {
    return bridge.pickDirectory({ title: prompt, defaultPath });
  }
  return post<PickDirectoryResponse>(
    "/api/files/pick-dir",
    { prompt: prompt || undefined, default_path: defaultPath || undefined },
    "pickLocalDir",
  );
}

/** Opens an `obsidian://` URI safely (works in Electron via shell.openExternal and in browsers). */
export function openObsidianUri(uri?: string | null) {
  if (!uri || !uri.startsWith("obsidian://")) return;
  window.open(uri, "_blank", "noopener,noreferrer");
}
