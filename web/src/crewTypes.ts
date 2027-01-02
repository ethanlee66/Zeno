import type { DomainId } from "./types";

/** `check` only looks at the work of the others. */
export type CrewMemberKind = "build" | "check";
export interface CrewMember {
  id: string; name: string; kind: CrewMemberKind; duty: string;
  /** As `encodeLogo` writes it; empty: the default one. */
  logo: string;
  /** Its child topic; empty until it gets its first work. */
  child_id: string;
}
/** What the owner and a member said besides its work. */
export interface TalkLine { at: string; owner: boolean; text: string }
/** A lead (the chat topic `chat_session`) with its members, for one repository. */
export interface Crew {
  id: string; name: string; workspace: DomainId; repo: string; chat_session: string; logo: string; brief: string;
  members: CrewMember[];
}
/** What is changed of a crew: nothing else is touched. A member without an id is a new one. */
export interface CrewChange {
  name?: string; logo?: string; brief?: string;
  members?: Array<{ id?: string; name?: string; duty?: string; logo?: string }>;
  remove?: string[];
}
/** Whose step a dispatch is. `failed`: it ended, and was not passed. */
export interface CrewMemberRef { id: string; name: string; failed: boolean }
/** On a member's child topic. `note`: a short word on its part of the newest job. */
export interface CrewChildMember extends CrewMemberRef { kind: CrewMemberKind; note: string | null }
/** The newest job is finished and passed: the last session that changed code. */
export interface CrewDelivery {
  member_id: string; domain: DomainId; proposal_id: string; branch: string | null;
  /** The owner asked for the push; `url`: the pull request its reply names. */
  sent: { running: boolean; url: string | null } | null;
}
export interface CrewOfTopic { id: string; name: string; logo: string; delivery: CrewDelivery | null }
