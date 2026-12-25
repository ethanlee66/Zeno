import link, { type LinkErrorCode } from "../modules/zeno-link/src/ZenoLink";
import { parseTopics, type Topic } from "./logic/chat.ts";
import {
  expectedHashes,
  missingGroupIds,
  obj,
  parseAccent,
  parseCards,
  parseGroup,
  parseGroups,
  parsePermissions,
  parseWorkspaces,
  type Card,
  type Group,
  type Json,
  type Permission,
  type Snapshot,
  type Workspace,
} from "./logic/model.ts";
import type { Decision, Reply } from "./logic/results.ts";
import type { TrayWire } from "./logic/files.ts";
import type { Stream, Wire } from "./logic/chatter.ts";
import type { TodoWire } from "./logic/todoStore.ts";
import { parseSource, parseTodoData, type Source } from "./logic/todos.ts";
import type { Plan } from "./logic/session.ts";
import type { TalkWire } from "./logic/talk.ts";
import type { Accent } from "./logic/tokens.ts";

const READ_MS = 30_000;
const WRITE_MS = 30_000;
/** Approving starts the session before the computer answers. */
const APPROVE_MS = 120_000;
const GET_RETRY_DELAY_MS = 600;
const GET_RETRY_BUDGET_MS = 15_000;
const META_TTL_MS = 5 * 60_000;

let metaLoadedAt = 0;

/** `null` when no answer arrived. Bodies are never logged. */
async function call(
  method: "GET" | "POST",
  path: string,
  body: Json | null,
  timeoutMs: number,
  sendId: string | null = null,
): Promise<Reply> {
  const startedAt = Date.now();
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      const res = await link.request(method, path, body && JSON.stringify(body), timeoutMs, sendId);
      return { status: res.status, body: obj(parsed(res.body)) };
    } catch (e) {
      // Retry safe GETs once on fast transport drops (e.g. relay route switches), never on POSTs or full timeouts.
      const retryable =
        method === "GET" &&
        attempt === 0 &&
        linkErrorCode(e) === "unreachable" &&
        Date.now() - startedAt < GET_RETRY_BUDGET_MS;
      if (!retryable) return null;
      await new Promise((done) => setTimeout(done, GET_RETRY_DELAY_MS));
    }
  }
  return null;
}
/** `null` for anything but JSON, e.g. a proxy's error page; the status says enough then. */
function parsed(text: string | null): unknown {
  try {
    return JSON.parse(text ?? "");
  } catch {
    return null;
  }
}
const get = (path: string) => call("GET", path, null, READ_MS);
const post = (path: string, body: Json, timeoutMs = WRITE_MS) => call("POST", path, body, timeoutMs);

/** Everything the lists show, or `null` when a part is missing: a partial answer must not read as "nothing waiting". */
export async function loadSnapshot(
  before: { workspaces: Workspace[]; accent: Accent | null },
  refreshMeta = false,
): Promise<Snapshot | null> {
  const startedAt = Date.now();
  const needMeta =
    refreshMeta ||
    before.workspaces.length === 0 ||
    before.accent === null ||
    startedAt - metaLoadedAt > META_TTL_MS;
  const [cardsReply, groupsReply, permissionsReply, workspacesReply, looksReply] = await Promise.all([
    // `session_live` marks the cards whose session is running now (`session_active`).
    get("/api/proposals?session_live=1"),
    get("/api/task_groups?domain=all"),
    get("/api/chat/permission/pending"),
    needMeta ? get("/api/domains") : Promise.resolve(null),
    needMeta ? get("/api/settings/appearance") : Promise.resolve(null),
  ]);
  if (cardsReply?.status !== 200 || groupsReply?.status !== 200 || permissionsReply?.status !== 200) {
    return null;
  }
  if (needMeta && workspacesReply?.status === 200 && looksReply?.status === 200) {
    metaLoadedAt = startedAt;
  }
  const cards = parseCards(cardsReply.body.proposals);
  const groups = parseGroups(groupsReply.body.groups);
  const more = await Promise.all(
    missingGroupIds(cards, groups).map((id) =>
      get(`/api/task_groups?domain=all&gid=${encodeURIComponent(id)}`),
    ),
  );
  // 404: the group is gone and its cards are decided one by one.
  if (more.some((r) => r?.status !== 200 && r?.status !== 404)) return null;
  for (const r of more) {
    const g = r?.status === 200 ? parseGroup(r.body) : null;
    if (g) groups.push(g);
  }
  return {
    cards,
    groups,
    permissions: parsePermissions(permissionsReply.body.permissions, startedAt),
    workspaces:
      workspacesReply?.status === 200 ? parseWorkspaces(workspacesReply.body.domains) : before.workspaces,
    accent: looksReply?.status === 200 ? parseAccent(looksReply.body) : before.accent,
    startedAt,
  };
}

export const loadSession = (card: Card): Promise<Reply> =>
  get(
    `/api/proposals/session/status?domain=${encodeURIComponent(card.domain)}&id=${encodeURIComponent(card.id)}`,
  );

/** Sends the hash of the card as shown, so a card changed since is refused. Never opens an app on the computer. */
export const approveCard = (card: Card): Promise<Reply> =>
  post(
    "/api/proposals/session/approve",
    {
      domain: card.domain,
      id: card.id,
      confirm: true,
      expected_hash: card.hash,
      payload: { open_app: false },
    },
    APPROVE_MS,
  );
export const rejectCard = (card: Card): Promise<Reply> =>
  post("/api/proposals/session/reject", { domain: card.domain, id: card.id });
export const approveGroup = (group: Group): Promise<Reply> =>
  post(
    "/api/task_groups/approve",
    { domain: group.domain, gid: group.id, confirm: true, expected_hashes: expectedHashes(group) },
    APPROVE_MS,
  );
export const rejectGroup = (group: Group): Promise<Reply> =>
  post("/api/task_groups/reject", { domain: group.domain, gid: group.id });
export const decide = (p: Permission, decision: Decision): Promise<Reply> =>
  post("/api/chat/permission/decide", { session_id: p.sessionId, request_id: p.id, decision });

let lastStream = 0;
function stream(
  path: string,
  body: Json,
  sendId: string | null,
  onFrame: (event: string, data: unknown, seq: number) => void,
): Stream {
  const id = `chat-${++lastStream}`;
  let finish: (reply: Reply) => void = () => {};
  const ended = new Promise<Reply>((resolve) => {
    finish = resolve;
  });
  const sub = link.addListener("stream", (e) => {
    if (e.id !== id) return;
    if (e.kind === "frame") {
      onFrame(e.event, parsed(e.data), e.seq ?? 0);
    } else if (e.kind === "end") {
      sub.remove();
      if (e.reason === "closed") finish({ status: 200, body: {} });
      else finish(e.status === null ? null : { status: e.status, body: obj(parsed(e.body)) });
    }
  });
  link.openStream(id, path, JSON.stringify(body), sendId);
  return {
    ended,
    close: () => {
      sub.remove();
      link.closeStream(id);
      finish(null);
    },
  };
}
const newId = (): string =>
  Array.from({ length: 24 }, () => Math.floor(Math.random() * 16).toString(16)).join("");
export const chatWire: Wire = {
  get,
  post: (path, body, sendId) => call("POST", path, body, WRITE_MS, sendId),
  stream,
  wait: (ms) => new Promise((done) => setTimeout(done, ms)),
  newId,
  now: Date.now,
};
export const talkWire: TalkWire = {
  get,
  post: (path, body, slow, sendId) => call("POST", path, body, slow ? APPROVE_MS : WRITE_MS, sendId),
  wait: chatWire.wait,
  newId,
};
const planPath = (card: Card, action = ""): string =>
  `/api/proposals/${encodeURIComponent(card.domain)}/${encodeURIComponent(card.id)}/design${action}`;
export const loadPlan = (card: Card): Promise<Reply> => get(planPath(card));
export const approvePlan = (card: Card, plan: Plan): Promise<Reply> =>
  post(planPath(card, "/approve"), { expected_hash: plan.hash }, APPROVE_MS);
export const revisePlan = (card: Card, note: string): Promise<Reply> =>
  post(planPath(card, "/revise"), { note }, APPROVE_MS);
export const todoWire: TodoWire = {
  load: async () => {
    const reply = await get("/api/overview");
    return reply?.status === 200 ? parseTodoData(reply.body) : null;
  },
  // Starting a task takes as long as approving one.
  post: (path, body, sendId) =>
    call("POST", path, body, path === "/api/sessions/send" ? APPROVE_MS : WRITE_MS, sendId),
  newId,
};
/** `null` when the computer does not have the message any more. */
export async function loadSource(domain: string, id: string): Promise<Source | null> {
  const reply = await get(
    `/api/message/context?domain=${encodeURIComponent(domain)}&id=${encodeURIComponent(id)}`,
  );
  return reply?.status === 200 ? parseSource(reply.body) : null;
}
/** The console's limit for pictures it makes smaller. */
const IMAGE_EDGE = 2000;
const UPLOAD_MS = 300_000;
export const trayWire: TrayWire = {
  upload: async (session, uri, name) => {
    const path = `/api/chat/attachments/${encodeURIComponent(session)}?name=${encodeURIComponent(name)}`;
    try {
      const res = await link.upload(path, uri, UPLOAD_MS);
      return { status: res.status, body: obj(parsed(res.body)) };
    } catch {
      return null;
    }
  },
  shrink: (uri) => link.shrinkImage(uri, IMAGE_EDGE).catch(() => null),
};
export async function loadTopics(): Promise<Topic[] | null> {
  const reply = await get("/api/chat/sessions");
  return reply?.status === 200 ? parseTopics(reply.body.sessions) : null;
}

const LINK_ERRORS: readonly LinkErrorCode[] = [
  "bad_code",
  "pairing_invalid",
  "rate_limited",
  "unreachable",
  "timeout",
  "not_paired",
  "failed",
];
export const linkErrorCode = (e: unknown): LinkErrorCode =>
  LINK_ERRORS.find((c) => c === obj(e).code) ?? "failed";
