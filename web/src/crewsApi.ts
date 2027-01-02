import { get, post } from "./api";
import type { Crew, CrewChange, LeadHandover, MemberNote, TalkLine } from "./crewTypes";
import type { DomainId } from "./types";

export const fetchCrews = (signal?: AbortSignal) => get<{ ok: boolean; crews: Crew[] }>("/api/crews", undefined, "chatSessions", signal);
/** Makes a crew for `repo`, with its lead's topic. */
export const createCrew = (fields: { repo: string; workspace?: DomainId; name?: string; logo?: string }) => post<{ ok: boolean; crew: Crew }>("/api/crews/save", fields);
/** `added`: the ids of the new members. */
export const changeCrew = (id: string, change: CrewChange) => post<{ ok: boolean; crew: Crew; added: string[] }>("/api/crews/amend", { id, ...change });
export const deleteCrew = (id: string) => post<{ ok: boolean }>("/api/crews/delete", { id });

export const fetchTalk = (id: string, member: string, signal?: AbortSignal) => get<{ ok: boolean; lines: TalkLine[] }>("/api/crews/talk", { id, member }, "chatSessions", signal);
/** `child_id`: the message was work, and went to the member as a new job. */
export const sendTalk = (id: string, member: string, text: string) => post<{ ok: boolean; crew: Crew; lines: TalkLine[]; child_id?: string }>("/api/crews/talk", { id, member, text });

export const fetchNotes = (id: string, member: string, signal?: AbortSignal) => get<{ ok: boolean; notes: MemberNote[] }>("/api/crews/notes", { id, member }, "chatSessions", signal);
export const forgetNote = (id: string, member: string, note: string) => post<{ ok: boolean; notes: MemberNote[] }>("/api/crews/notes/forget", { id, member, note });

export const fetchHandover = (id: string, signal?: AbortSignal) => get<{ ok: boolean; handover: LeadHandover | null }>("/api/crews/handover", { id }, "chatSessions", signal);
