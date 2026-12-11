import { openLocalFileApi } from "../api";
import { tr } from "../i18n";

const KNOWN_UNIX_ROOT_RE = /^\/(?:Users|home|Volumes|tmp|private|var|opt|Applications|Library|Desktop|Documents|Downloads)\//;
const WIN_ABS_RE = /^[A-Za-z]:[\\/][^<>:"|?*\r\n]+$/;
const SHELL_NOISE_RE = /(?:&&|\|\||[;|\r\n]|\$\(|`|\s--?[A-Za-z])/;

export function stripAngleBrackets(raw: string): string {
  const s = raw.trim();
  return s.startsWith("<") && s.endsWith(">") && s.length >= 2 ? s.slice(1, -1).trim() : s;
}

export function normalizeLocalFilePath(raw: string): string {
  const text = stripAngleBrackets(raw);
  if (/^file:\/\//i.test(text)) {
    let rest = text.slice(7);
    if (/^localhost\//i.test(rest)) rest = rest.slice(9);
    let decoded = rest;
    try { decoded = decodeURIComponent(rest); } catch { /* keep the raw text when it is not valid percent-encoding */ }
    if (/^\/[A-Za-z]:/.test(decoded)) decoded = decoded.slice(1);
    return decoded;
  }
  return text;
}

export function isLikelyLocalFilePath(raw: string, allowAnyAbsolute = false): boolean {
  const text = stripAngleBrackets(raw);
  if (!text || text.length > 1024 || SHELL_NOISE_RE.test(text)) return false;
  if (/^file:\/\//i.test(text)) {
    const normalized = normalizeLocalFilePath(text);
    return normalized.length > 1 && (normalized.startsWith("/") || WIN_ABS_RE.test(normalized));
  }
  if (text.startsWith("~/")) return text.length > 2 && !text.startsWith("~//");
  if (WIN_ABS_RE.test(text)) return true;
  if (text.startsWith("/") && !text.startsWith("//")) {
    if (text === "/mcp" || text.startsWith("/api/") || text.startsWith("/mcp/")) return false;
    if (KNOWN_UNIX_ROOT_RE.test(text) || allowAnyAbsolute) return text.replace(/\/+$/, "").split("/").filter(Boolean).length >= 2;
  }
  return false;
}

function stripLocationFragment(pathText: string): string {
  const hashIdx = pathText.indexOf("#");
  const noHash = hashIdx > 0 ? pathText.slice(0, hashIdx) : pathText;
  return noHash.replace(/:\d+(?::\d+)?$/, "");
}

export function extractFileBasename(rawPath: string): string {
  const normalized = normalizeLocalFilePath(rawPath).replace(/[\\/]+$/, "");
  if (!normalized) return rawPath;
  const idx = Math.max(normalized.lastIndexOf("/"), normalized.lastIndexOf("\\"));
  return idx >= 0 ? normalized.slice(idx + 1) || normalized : normalized;
}

export function extractFileDisplayName(rawPath: string, explicitLabel?: string): string {
  const trimmed = explicitLabel?.trim();
  if (trimmed) {
    let unwrapped = trimmed;
    for (const mark of ["`", "***", "**", "*"]) {
      if (unwrapped.startsWith(mark) && unwrapped.endsWith(mark) && unwrapped.length > mark.length * 2) {
        unwrapped = unwrapped.slice(mark.length, -mark.length).trim();
      }
    }
    if (unwrapped && !isLikelyLocalFilePath(unwrapped, true) && !/^file:\/\//i.test(unwrapped)) {
      return unwrapped;
    }
    if (unwrapped) return extractFileBasename(unwrapped);
  }
  return extractFileBasename(rawPath);
}

export function getFileExtension(rawPath: string): string {
  const base = extractFileBasename(stripLocationFragment(normalizeLocalFilePath(rawPath)));
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

export async function openLocalFile(rawPath: string, reveal = false): Promise<{ ok: boolean; path?: string; error?: string }> {
  const desktopOpen = typeof window !== "undefined" ? window.zenoDesktop?.openLocalFile : undefined;
  if (desktopOpen) {
    try {
      return await desktopOpen(rawPath, { reveal });
    } catch {
      // Fall back to local backend HTTP API if IPC fails or is unavailable
    }
  }
  try {
    return await openLocalFileApi(rawPath, reveal);
  } catch (err) {
    const message = err instanceof Error ? err.message : tr().common.openFileFailed;
    return { ok: false, error: message };
  }
}
