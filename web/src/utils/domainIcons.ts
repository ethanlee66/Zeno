import { useCallback, useEffect, useState } from "react";
import {
  BookOpen, Briefcase, Building2, Camera, Code2, Coffee, Compass, FolderKanban,
  GitBranch, Globe, GraduationCap, Heart, Home, Laptop, Layers, Leaf,
  Music, Palette, Rocket, Sparkles, Target, Terminal, User, Wallet,
  type LucideIcon,
} from "lucide-react";
import type { DomainId, DomainInfo } from "../types";

export type DomainIconTone = "tinted" | "mono";

export type DomainIconId =
  | "briefcase" | "building" | "laptop" | "terminal" | "code" | "git-branch"
  | "folder" | "layers" | "compass" | "rocket" | "target" | "sparkles"
  | "user" | "home" | "heart" | "coffee" | "book" | "graduation"
  | "palette" | "music" | "camera" | "wallet" | "globe" | "leaf";

export interface DomainIconEntry {
  id: DomainIconId;
  Icon: LucideIcon;
}

export const DOMAIN_ICONS: DomainIconEntry[] = [
  { id: "briefcase", Icon: Briefcase },
  { id: "building", Icon: Building2 },
  { id: "laptop", Icon: Laptop },
  { id: "terminal", Icon: Terminal },
  { id: "code", Icon: Code2 },
  { id: "git-branch", Icon: GitBranch },
  { id: "folder", Icon: FolderKanban },
  { id: "layers", Icon: Layers },
  { id: "compass", Icon: Compass },
  { id: "rocket", Icon: Rocket },
  { id: "target", Icon: Target },
  { id: "sparkles", Icon: Sparkles },
  { id: "user", Icon: User },
  { id: "home", Icon: Home },
  { id: "heart", Icon: Heart },
  { id: "coffee", Icon: Coffee },
  { id: "book", Icon: BookOpen },
  { id: "graduation", Icon: GraduationCap },
  { id: "palette", Icon: Palette },
  { id: "music", Icon: Music },
  { id: "camera", Icon: Camera },
  { id: "wallet", Icon: Wallet },
  { id: "globe", Icon: Globe },
  { id: "leaf", Icon: Leaf },
];

const ICON_MAP: Record<DomainIconId, LucideIcon> = Object.fromEntries(
  DOMAIN_ICONS.map((e) => [e.id, e.Icon]),
) as Record<DomainIconId, LucideIcon>;

const VALID_ICON_IDS = new Set<string>(DOMAIN_ICONS.map((e) => e.id));
const FALLBACK_CYCLE: DomainIconId[] = ["folder", "compass", "layers", "globe"];

const KEY_ICONS = "zeno.pref.domainIcons";
const KEY_TONE = "zeno.pref.domainIconTone";

export interface DomainIconPrefs {
  icons: Record<DomainId, DomainIconId>;
  tone: DomainIconTone;
}

function readIcons(): Record<DomainId, DomainIconId> {
  try {
    const raw = localStorage.getItem(KEY_ICONS);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<DomainId, DomainIconId> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (typeof v === "string" && VALID_ICON_IDS.has(v)) out[k] = v as DomainIconId;
    }
    return out;
  } catch {
    return {};
  }
}

function readTone(): DomainIconTone {
  try {
    return localStorage.getItem(KEY_TONE) === "mono" ? "mono" : "tinted";
  } catch {
    return "tinted";
  }
}

type Listener = (next: DomainIconPrefs) => void;
const listeners = new Set<Listener>();
let currentPrefs: DomainIconPrefs = { icons: readIcons(), tone: readTone() };

function broadcast(next: DomainIconPrefs) {
  currentPrefs = next;
  try {
    localStorage.setItem(KEY_ICONS, JSON.stringify(next.icons));
    localStorage.setItem(KEY_TONE, next.tone);
  } catch { /* storage unavailable */ }
  for (const fn of listeners) fn(next);
}

export function defaultDomainIconId(domain: Pick<DomainInfo, "is_default" | "work">, index: number): DomainIconId {
  if (domain.is_default && !domain.work) return "user";
  if (domain.work) return index === 0 ? "briefcase" : FALLBACK_CYCLE[index % FALLBACK_CYCLE.length];
  return index % 2 === 0 ? "compass" : FALLBACK_CYCLE[index % FALLBACK_CYCLE.length];
}

export function resolveDomainIcon(
  domain: Pick<DomainInfo, "id" | "is_default" | "work">,
  index: number,
  overrides: Record<DomainId, DomainIconId>,
): { id: DomainIconId; Icon: LucideIcon; isCustom: boolean } {
  const custom = overrides[domain.id];
  if (custom && ICON_MAP[custom]) return { id: custom, Icon: ICON_MAP[custom], isCustom: true };
  const def = defaultDomainIconId(domain, index);
  return { id: def, Icon: ICON_MAP[def], isCustom: false };
}

export function useDomainIconPrefs() {
  const [prefs, setPrefs] = useState<DomainIconPrefs>(() => currentPrefs);

  useEffect(() => {
    const onChange: Listener = (next) => setPrefs(next);
    listeners.add(onChange);
    return () => { listeners.delete(onChange); };
  }, []);

  const setDomainIcon = useCallback((domainId: DomainId, iconId: DomainIconId | null) => {
    const nextIcons = { ...currentPrefs.icons };
    if (iconId) nextIcons[domainId] = iconId;
    else delete nextIcons[domainId];
    broadcast({ ...currentPrefs, icons: nextIcons });
  }, []);

  const setTone = useCallback((tone: DomainIconTone) => {
    broadcast({ ...currentPrefs, tone });
  }, []);

  return { ...prefs, setDomainIcon, setTone };
}
