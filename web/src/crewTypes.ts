import type { DomainId } from "./types";

/** `check` only looks at the work of the others, `look` only finds out what is going on. */
export type CrewMemberKind = "build" | "check" | "look";
export interface CrewMember {
  id: string; name: string; kind: CrewMemberKind; duty: string;
  /** As `encodeLogo` writes it; empty: the default one. */
  logo: string;
  /** Its child topic; empty until it gets its first work. */
  child_id: string;
}
/** What the owner and a member said besides its work. */
export interface TalkLine { at: string; owner: boolean; text: string }
/** What a member learned in an earlier job. */
export interface MemberNote { id: string; at: string; text: string }
/** What the lead goes on with in a fresh engine session. */
export interface LeadHandover { at: string; text: string }
/** A lead (the chat topic `chat_session`) with its members. `repo`: the main repository, which stays; `other_repos` is missing while there are none. */
export interface Crew {
  id: string; name: string; workspace: DomainId; repo: string; other_repos?: string[]; chat_session: string; logo: string; brief: string;
  members: CrewMember[];
}
/** What is changed of a crew: nothing else is touched. A member without an id is a new one. */
export interface CrewChange {
  name?: string; logo?: string; brief?: string;
  /** All of them. */
  other_repos?: string[];
  members?: Array<{ id?: string; name?: string; duty?: string; logo?: string }>;
  remove?: string[];
}
/** Whose step a dispatch is. `failed`: it ended, and was not passed. */
export interface CrewMemberRef { id: string; name: string; failed: boolean }
/** On a member's child topic. `note`: a short word on its part of the newest job. */
export interface CrewChildMember extends CrewMemberRef { kind: CrewMemberKind; note: string | null }
/** The newest job is finished and passed: the last session that changed the code of this repository. */
export interface CrewDelivery {
  repo: string; member_id: string; domain: DomainId; proposal_id: string; branch: string | null;
  /** The owner asked for the push; `url`: the pull request its reply names. */
  sent: { running: boolean; url: string | null } | null;
}
export interface CrewOfTopic { id: string; name: string; logo: string;
  /** One for each repository of the job; empty while nothing can be handed over. */
  deliveries: CrewDelivery[] }
