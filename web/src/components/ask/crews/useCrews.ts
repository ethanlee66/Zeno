import { useCallback, useMemo, useState } from "react";
import { changeCrew, deleteCrew, fetchCrews } from "../../../crewsApi";
import type { Crew } from "../../../crewTypes";
import { useT } from "../../../i18n";
import type { ChatSessionSummary } from "../../../types";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import type { ToastFn } from "../../../utils/useTodoActions";
import type { ConfirmOptions } from "../../ui";
import type { ChildTopics } from "../useChildTopics";
import type { CrewListActions } from "./CrewList";
import { memberLook } from "./crewLooks";
import { crewRows, edited, unsaved, withoutLook, withPatch, type CrewPatch, type CrewRow, type MemberPatch, type MemberRow } from "./crewRows";
import { useMemberTalk } from "./useMemberTalk";

export type CrewTab = "talk" | "profile";
/** The page of a lead has no member. */
const keyOf = (crewId: string, memberId = "") => `${crewId}/${memberId}`;

/** The crews of the topic list: which page is open, and what was changed in their profiles. */
export function useCrews({ sessions, refreshSessions, topics, activeId, onSelect, confirm, onToast }: {
  sessions: ChatSessionSummary[]; refreshSessions: () => Promise<unknown>; topics: ChildTopics;
  /** The chat shown; null for a new one. */
  activeId: string | null;
  onSelect: (sessionId: string) => void; confirm: (options: ConfirmOptions) => Promise<boolean>; onToast: ToastFn;
}) {
  const tt = useT(), t = tt.crews;
  const [crews, setCrews] = useState<Crew[]>([]);
  const [profile, setProfile] = useState<string | null>(null);
  const [patches, setPatches] = useState<Record<string, CrewPatch>>({});
  const [saving, setSaving] = useState(false);
  /** A new lead, or a member for that crew. */
  const [adding, setAdding] = useState<"lead" | { crewId: string } | null>(null);
  /** The bot whose look and name are being changed; a lead has no member. */
  const [editing, setEditing] = useState<{ crewId: string; memberId: string | null } | null>(null);

  // The topic list notices a change first: a new name, a member that got its topic, a crew made in another window.
  // What the lead changed shows once its turn is over, and a profile never opens on what it was before.
  const sig = useMemo(() => JSON.stringify(sessions.filter((s) => s.crew).map((s) => [s.crew!.id, s.crew!.name, s.crew!.logo, s.running, s.updated_at, s.children?.map((c) => c.member && [c.id, c.member.id, c.member.name])])), [sessions]);
  usePolling(async (signal) => {
    const res = await fetchCrews(signal);
    if (!signal.aborted) setCrews((shown) => (JSON.stringify(shown) === JSON.stringify(res.crews) ? shown : res.crews));
  }, sig === "[]" ? null : "focus", `${sig}${profile}`);
  const rows = useMemo(() => crewRows(sessions, crews), [sessions, crews]);

  const drafted = useCallback((row: CrewRow): Crew | null => row.crew && withPatch(row.crew, patches[row.id]), [patches]);
  const edit = ({ id, crew }: CrewRow, change: CrewPatch) => { if (crew) setPatches((all) => ({ ...all, [id]: edited(crew, all[id], change) })); };
  const editMember = (row: CrewRow, id: string, change: MemberPatch) => edit(row, { members: { [id]: change } });
  const dropPatch = (id: string) => setPatches(({ [id]: _, ...rest }) => rest);

  const { open, openChild, openMember: openWithoutTopic, close } = topics;
  const page = useMemo(() => {
    if (open?.kind === "child") {
      const row = rows.find((r) => r.members.some((m) => m.childId === open.id));
      return row ? { row, memberId: row.members.find((m) => m.childId === open.id)!.id } : null;
    }
    const row = open?.kind === "member" ? rows.find((r) => r.id === open.crewId) : undefined;
    return row && open?.kind === "member" && row.members.some((m) => m.id === open.memberId) ? { row, memberId: open.memberId } : null;
  }, [open, rows]);
  /** The crew whose lead the chat is with, also while a child topic covers it. */
  const chat = rows.find((r) => r.lead.id === activeId) ?? null;
  // A member that is gone covers nothing.
  const covering = open?.kind === "member" && !page ? null : open;
  const lead = covering ? null : chat;
  const member = page && (page.row.members.find((m) => m.id === page.memberId) ?? null);
  const shown = page ?? (lead && { row: lead, memberId: "" });
  const key = shown && keyOf(shown.row.id, shown.memberId);
  const tab: CrewTab = key !== null && profile === key ? "profile" : "talk";

  const openMember = useCallback((row: CrewRow, member: Pick<MemberRow, "id" | "childId">, to: CrewTab = "talk") => {
    setProfile(to === "profile" ? keyOf(row.id, member.id) : null);
    if (member.childId) openChild(member.childId); else openWithoutTopic(row.id, member.id);
  }, [openChild, openWithoutTopic]);

  const putCrew = (crew: Crew) => setCrews((all) => (all.some((c) => c.id === crew.id) ? all.map((c) => (c.id === crew.id ? crew : c)) : [...all, crew]));
  const { openRef } = topics;
  const talk = useMemberTalk({
    crewId: page?.row.id ?? null, memberId: page?.memberId ?? "", onCrew: putCrew, onToast,
    onWork: async (crewId, memberId, childId) => {
      await refreshSessions();
      const now = openRef.current;
      if (now?.kind === "member" && now.crewId === crewId && now.memberId === memberId) openChild(childId);
    },
  });

  const save = async (row: CrewRow) => {
    const change = row.crew && unsaved(row.crew, patches[row.id]);
    if (!change) return;
    setSaving(true);
    try {
      putCrew((await changeCrew(row.id, change)).crew);
      dropPatch(row.id);
      void refreshSessions();
    } catch (err) {
      onToast(errMsg(err, t.saveFailed), { tone: "error" });
    } finally {
      setSaving(false);
    }
  };

  /** The dialog closes last: opened again at once, it must not start from the old name and look. */
  const savedBot = async (crew: Crew, memberId: string | null) => {
    putCrew(crew);
    setPatches((all) => { const patch = all[crew.id]; return patch ? { ...all, [crew.id]: withoutLook(patch, memberId) } : all; });
    await refreshSessions();
    setEditing(null);
  };
  const remove = async (row: CrewRow) => {
    if (!await confirm({ title: t.removeTitle(row.name), description: t.removeDesc, confirmText: t.remove, cancelText: tt.common.cancel, tone: "danger" })) return;
    try {
      await deleteCrew(row.id);
      dropPatch(row.id);
      if (open?.kind === "member" && open.crewId === row.id) close();
    } catch (err) {
      onToast(errMsg(err, t.removeFailed), { tone: "error" });
    }
    await refreshSessions();
  };
  const created = async (crew: Crew) => {
    setAdding(null);
    putCrew(crew);
    await refreshSessions();
    setProfile(null);
    onSelect(crew.chat_session);
  };

  const createdMember = (crew: Crew, memberId: string) => {
    setAdding(null);
    putCrew(crew);
    setProfile(null);
    onSelect(crew.chat_session);
    openWithoutTopic(crew.id, memberId);
  };

  const lookOf = useCallback((childId: string, memberId: string) => {
    const member = rows.flatMap((r) => r.members).find((m) => m.childId === childId);
    return memberLook(member?.id ?? memberId, member?.logo);
  }, [rows]);

  const list: CrewListActions = {
    rows, openKey: page && keyOf(page.row.id, page.memberId), onAdd: () => setAdding("lead"), onAddMember: (row) => setAdding({ crewId: row.id }),
    onOpenLead: (row) => { setProfile(null); onSelect(row.lead.id); }, onOpenMember: (row, member) => openMember(row, member),
    onEdit: (row, member) => setEditing({ crewId: row.id, memberId: member?.id ?? null }), onDelete: (row) => void remove(row),
  };
  // Only what was read can be edited. Once the bot is gone, what was typed for it must not reach another one.
  const editedRow = editing && rows.find((r) => r.id === editing.crewId && r.crew !== null);
  const editedMember = editedRow?.members.find((m) => m.id === editing?.memberId) ?? null;
  const editedBot = editing && editedRow && (editedMember || editing.memberId === null) ? { crew: editedRow, member: editedMember } : null;
  if (editing && !editedBot) setEditing(null);
  return {
    list, chat, lead, page, member, covering, tab, setTab: (next: CrewTab) => setProfile(next === "profile" ? key : null),
    drafted, isDirty: (row: CrewRow) => row.crew !== null && unsaved(row.crew, patches[row.id]) !== null,
    edit, editMember, save, discard: (row: CrewRow) => dropPatch(row.id), saving, openMember, lookOf, talk, toMember: t.toMember,
    /** The dialog for a bot that is there; null while it is closed. */
    editing: editedBot && { ...editedBot, onClose: () => setEditing(null), onSaved: (crew: Crew) => savedBot(crew, editedMember?.id ?? null) },
    /** The dialog for a new one; null while it is closed. */
    adding: adding && { crew: adding === "lead" ? null : rows.find((r) => r.id === adding.crewId) ?? null, rows, onClose: () => setAdding(null), onLead: (crew: Crew) => void created(crew), onMember: createdMember },
  };
}

export type Crews = ReturnType<typeof useCrews>;
