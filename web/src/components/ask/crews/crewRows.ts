import type { Crew, CrewChange, CrewDelivery, CrewMember, CrewMemberKind } from "../../../crewTypes";
import type { ChatSessionSummary, ChildView, DomainRepo } from "../../../types";
import { childrenSummary, childStatus, isWorking, type TopicStatus } from "../childTopics";

export interface MemberRow {
  id: string; name: string; kind: CrewMemberKind; duty: string; logo: string;
  /** Its child topic, also while that is not in the list. */
  childId: string | null;
  child: ChildView | null;
}
export interface CrewRow {
  id: string; name: string; logo: string;
  lead: ChatSessionSummary;
  members: MemberRow[];
  /** Other work the lead's topic handed out. */
  others: ChildView[];
  /** Null while `/api/crews` was not read: then only members with a topic are known. */
  crew: Crew | null;
}

/** The crews of the topic list, oldest first, so that no row moves while one of them works. */
export function crewRows(sessions: ChatSessionSummary[], crews: Crew[]): CrewRow[] {
  const at = (id: string) => { const i = crews.findIndex((c) => c.id === id); return i < 0 ? crews.length : i; };
  return sessions.filter((s) => s.crew).sort((a, b) => at(a.crew!.id) - at(b.crew!.id)).map((lead) => {
    const { id, name, logo } = lead.crew!, children = lead.children ?? [];
    const crew = crews.find((c) => c.id === id) ?? null;
    const members = crew ? crew.members.map((m) => memberRow(m, children)) : children.flatMap((c) => (
      c.member ? [{ id: c.member.id, name: c.member.name, kind: c.member.kind, duty: "", logo: "", childId: c.id, child: c }] : []
    ));
    const own = new Set(members.map((m) => m.childId));
    return { id, name, logo, lead, members, others: children.filter((c) => !own.has(c.id)), crew };
  });
}

function memberRow(m: CrewMember, children: ChildView[]): MemberRow {
  const child = children.find((c) => c.member?.id === m.id) ?? children.find((c) => c.id === m.child_id) ?? null;
  return { id: m.id, name: m.name, kind: m.kind, duty: m.duty, logo: m.logo, childId: child?.id ?? (m.child_id || null), child };
}

/** What a member's row says at its end: nothing while it has nothing to do. `text` replaces the name of the status. */
export function memberMark(child: ChildView | null): { status: TopicStatus; text: string | null } | null {
  if (!child) return null;
  const note = child.member?.note ?? null, status = childStatus(child);
  if (isWorking(child.state)) return { status, text: note };
  if (child.member?.failed) return { status: "failed", text: note };
  return status === "done" || status === "stopped" || status === "expired" ? null : { status, text: null };
}

/** The lead's own work first, then what its members are at; what they finished is on their own rows. */
export function leadMark(row: CrewRow, running: boolean): "running" | "needs_owner" | null {
  const of = childrenSummary(row.members.flatMap((m) => m.child ?? []));
  if (of === "needs_owner") return of;
  return running || of === "running" ? "running" : null;
}

const NEWS: TopicStatus[] = ["needs_owner", "running", "failed", "result", "queued"];
/** The member a folded crew speaks of: what waits for the owner first, then the work, then how it ended. */
export function crewNews(row: CrewRow): { member: MemberRow; mark: NonNullable<ReturnType<typeof memberMark>> } | null {
  const marked = row.members.flatMap((member) => { const mark = memberMark(member.child); return mark ? [{ member, mark }] : []; });
  return marked.sort((a, b) => NEWS.indexOf(a.mark.status) - NEWS.indexOf(b.mark.status))[0] ?? null;
}

/** What can be handed over, or was, under the lead's last reply; what was not yet is left out while anyone changes or checks code. */
export function deliveriesOf(lead: ChatSessionSummary | undefined, streaming: boolean): CrewDelivery[] {
  const all = lead?.crew?.deliveries ?? [];
  if (!all.length || streaming || lead?.running) return [];
  // Who pushes one repository is at work on nothing else.
  const pushing = new Set(all.filter((d) => d.sent?.running).map((d) => d.member_id));
  return lead?.children?.some((c) => c.member && c.member.kind !== "look" && isWorking(c.state) && !pushing.has(c.member.id)) ? all.filter((d) => d.sent) : all;
}

/** A repository is called like its directory. */
export const repoName = (path: string): string => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
/** A crew is only made for repositories the owner registered, not for what a scan found. */
export const isRegisteredGit = (r: DomainRepo): boolean => r.is_git && r.exists && r.source !== "sources_scan";
/** The repositories of its workspace that the crew can have as well, as the server checks it. */
export function addableRepos(crew: Crew, repos: DomainRepo[]): DomainRepo[] {
  const own = [crew.repo, ...(crew.other_repos ?? [])], names = new Set(own.map((p) => repoName(p).toLowerCase()));
  return own.length >= REPOS_MAX ? [] : repos.filter((r) => isRegisteredGit(r) && !own.includes(r.path) && !names.has(repoName(r.path).toLowerCase()));
}

/** What was changed in a profile and not saved yet: of the members only what was touched, as they also learn from their chats. Null: removed. */
export type MemberPatch = Partial<Pick<CrewMember, "name" | "duty" | "logo">> | null;
export type CrewPatch = Partial<Pick<Crew, "name" | "logo" | "brief" | "other_repos">> & { members?: Record<string, MemberPatch> };

/** The crew as its profile shows it. */
export function withPatch(crew: Crew, { members = {}, ...fields }: CrewPatch = {}): Crew {
  return { ...crew, ...fields, members: crew.members.flatMap((m) => (members[m.id] === null ? [] : [{ ...m, ...members[m.id] }])) };
}

/** Of a list only what is in it counts; one that is missing is empty. */
const isSame = (a: unknown, b: unknown): boolean => {
  const sorted = (list: unknown) => JSON.stringify([...((list ?? []) as string[])].sort());
  return Array.isArray(a) || Array.isArray(b) ? sorted(a) === sorted(b) : a === b;
};
const trimmed = (value: unknown) => (typeof value === "string" ? value.trim() : value);

/** `patch` with `change` on top. A field put back to what is saved is no longer touched: it would undo what is learned later. */
export function edited(crew: Crew, { members: touched = {}, ...fields }: CrewPatch = {}, { members: changed = {}, ...rest }: CrewPatch): CrewPatch {
  const differing = <T extends object>(from: T, to: Partial<T>) => Object.fromEntries(Object.entries(to).filter(([key, value]) => !isSame(value, from[key as keyof T]))) as Partial<T>;
  const members = crew.members.flatMap((m): Array<[string, MemberPatch]> => {
    const now = m.id in changed ? changed[m.id] && { ...touched[m.id], ...changed[m.id] } : touched[m.id];
    return now === undefined ? [] : [[m.id, now && differing<CrewMember>(m, now)]];
  });
  return { ...differing(crew, { ...fields, ...rest }), members: Object.fromEntries(members) };
}

/** `patch` after the look and the name of a lead (`memberId` null) or a member were saved on their own: what it held of both is out of date. */
export function withoutLook(patch: CrewPatch, memberId: string | null): CrewPatch {
  const rest = <T extends { name?: string; logo?: string }>({ name: _name, logo: _logo, ...others }: T) => others;
  if (memberId === null) return rest(patch);
  const touched = patch.members?.[memberId];
  return touched ? { ...patch, members: { ...patch.members, [memberId]: rest(touched) } } : patch;
}

/** What has to be saved of `patch`, field by field; null when nothing differs. */
export function unsaved(crew: Crew, patch: CrewPatch = {}): CrewChange | null {
  const differs = <T extends object>(from: T, to: Partial<T>) => Object.entries(to).filter(([key, value]) => !isSame(trimmed(value), trimmed(from[key as keyof T])));
  const { members: touched = {}, ...fields } = patch;
  const known = crew.members.filter((m) => m.id in touched);
  const members = known.flatMap((m) => {
    const changed = differs(m, touched[m.id] ?? {});
    return changed.length ? [{ id: m.id, ...Object.fromEntries(changed) }] : [];
  });
  const remove = known.filter((m) => touched[m.id] === null).map((m) => m.id);
  const change = { ...Object.fromEntries(differs(crew, fields)), ...(members.length && { members }), ...(remove.length && { remove }) };
  return Object.keys(change).length ? change : null;
}

/** The server's limits. */
export const NAME_MAX = 20, DUTY_MAX = 2000, MEMBERS_MAX = 8, REPOS_MAX = 8;

/** A name is the one thing that cannot be empty. */
export const isComplete = (crew: Crew): boolean => [crew, ...crew.members].every((x) => Boolean(x.name.trim()));
