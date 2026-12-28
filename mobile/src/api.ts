import link from "../modules/zeno-link/src/ZenoLink";
import { isConnectionDrop } from "./logic/linkErrors.ts";
import { parseTopics, type Topic } from "./logic/chat.ts";
import { parseChildPage, type ChildPage } from "./logic/children.ts";
import { parseEngines, type Engines } from "./logic/engine.ts";
import { parseOutboxDraft, parseOutboxDrafts, type OutboxDraft } from "./logic/drafts.ts";
import { parseHtmlPage, type HtmlPage, type HtmlQuery } from "./logic/htmlView.ts";
import { parseSpawnStatuses, type SpawnStatus } from "./logic/spawns.ts";
import {
  obj,
  parseAccent,
  parseCards,
  parseLocale,
  parsePermissions,
  parseWorkspaces,
  type Card,
  type Json,
  type Permission,
  type Snapshot,
  type Workspace,
} from "./logic/model.ts";
import type { Decision, Reply } from "./logic/results.ts";
import type { TrayWire } from "./logic/files.ts";
import type { Stream, Wire } from "./logic/chatter.ts";
import type { TodoWire } from "./logic/todoStore.ts";
import { parseTodoCard, type Feedback, type TodoCard } from "./logic/todoCard.ts";
import { parseSource, parseTodoData, type Source } from "./logic/todos.ts";
import { approvalOf, planPath, type Plan, type PlanAt } from "./logic/session.ts";
import type { TalkWire } from "./logic/talk.ts";
import type { Accent } from "./logic/tokens.ts";

const READ_MS = 30_000;
const WRITE_MS = 30_000;
/** Approving goes on with the session before the computer answers. */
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
        isConnectionDrop(e) &&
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
  before: { workspaces: Workspace[]; accent: Accent | null; locale?: string | null },
  refreshMeta = false,
): Promise<Snapshot | null> {
  const startedAt = Date.now();
  const needMeta =
    refreshMeta ||
    before.workspaces.length === 0 ||
    startedAt - metaLoadedAt > META_TTL_MS;
  const [cardsReply, permissionsReply, workspacesReply, looksReply, localeReply] = await Promise.all([
    // `session_live` marks the cards whose session is running now (`session_active`).
    get("/api/proposals?session_live=1"),
    get("/api/chat/permission/pending"),
    needMeta ? get("/api/domains") : Promise.resolve(null),
    needMeta ? get("/api/settings/appearance") : Promise.resolve(null),
    needMeta ? get("/api/settings/locale") : Promise.resolve(null),
  ]);
  if (cardsReply?.status !== 200 || permissionsReply?.status !== 200) return null;
  if (needMeta) {
    const complete = [workspacesReply, looksReply, localeReply].every((r) => r?.status === 200);
    metaLoadedAt = complete ? startedAt : 0;
  }
  return {
    cards: parseCards(cardsReply.body.proposals),
    permissions: parsePermissions(permissionsReply.body.permissions, startedAt),
    workspaces:
      workspacesReply?.status === 200 ? parseWorkspaces(workspacesReply.body.domains) : before.workspaces,
    accent: looksReply?.status === 200 ? parseAccent(looksReply.body) : before.accent,
    locale: localeReply?.status === 200 ? parseLocale(localeReply.body) : (before.locale ?? null),
    startedAt,
  };
}

/** One session that the list does not hold (yet). `null` without an answer, `undefined` when it does not exist. */
export async function loadCard(id: string): Promise<Card | null | undefined> {
  const reply = await get(`/api/proposals?session_live=1&id=${encodeURIComponent(id)}`);
  return reply?.status === 200 ? parseCards(reply.body.proposals).find((c) => c.id === id) : null;
}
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
export async function loadEngines(): Promise<Engines | null> {
  const reply = await get("/api/chat/engines");
  return reply?.status === 200 ? parseEngines(reply.body) : null;
}
export const loadPlan = (at: PlanAt): Promise<Reply> => get(planPath(at));
export const approvePlan = (at: PlanAt, plan: Plan): Promise<Reply> =>
  post(planPath(at, "/approve"), approvalOf(plan), APPROVE_MS);
export const revisePlan = (at: PlanAt, note: string): Promise<Reply> =>
  post(planPath(at, "/revise"), { note }, APPROVE_MS);
/** Starts a session before the computer answers; asking again too early would start it twice. */
const START = "/api/sessions/send";
export const todoWire: TodoWire = {
  load: async () => {
    const reply = await get("/api/overview");
    return reply?.status === 200 ? parseTodoData(reply.body) : null;
  },
  post: (path, body, sendId) => call("POST", path, body, path === START ? APPROVE_MS : WRITE_MS, sendId),
  newId,
  loadDismissed: () => link.getDismissedHandoffs(),
  saveDismissed: (entries) => link.rememberDismissedHandoffs(entries),
};
/** `null` when the computer does not have the message any more. */
export async function loadSource(domain: string, id: string): Promise<Source | null> {
  const reply = await get(
    `/api/message/context?domain=${encodeURIComponent(domain)}&id=${encodeURIComponent(id)}`,
  );
  return reply?.status === 200 ? parseSource(reply.body) : null;
}
/** `null` when the to-do has none, `undefined` without an answer. */
export async function loadTodoCard(domain: string, todoId: string): Promise<TodoCard | null | undefined> {
  const reply = await get(`/api/todos/card?domain=${encodeURIComponent(domain)}&todo_id=${encodeURIComponent(todoId)}`);
  return reply?.status === 200 ? parseTodoCard(reply.body.card) : undefined;
}
/** `null` takes the vote back. */
export const sendCardFeedback = async (domain: string, todoId: string, feedback: Feedback | null): Promise<boolean> =>
  landed(
    await post("/api/todos/card/feedback", {
      domain,
      todo_id: todoId,
      vote: feedback?.vote ?? null,
      ...(feedback?.reason ? { reason: feedback.reason } : {}),
    }),
  );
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

export async function loadOutbox(domain: string, todoId?: string): Promise<OutboxDraft[] | null> {
  const params = [`domain=${encodeURIComponent(domain)}`];
  if (todoId) params.push(`todo_id=${encodeURIComponent(todoId)}`);
  const reply = await get(`/api/outbox?${params.join("&")}`);
  return reply?.status === 200 ? parseOutboxDrafts(reply.body.items) : null;
}

export async function updateOutboxDraft(
  id: string,
  patch: { text?: string; status?: "copied" | "discarded" },
): Promise<OutboxDraft | null> {
  const reply = await post("/api/outbox/update", { id, ...patch });
  return reply?.status === 200 && reply.body.ok === true ? parseOutboxDraft(reply.body.draft) : null;
}

export async function loadChatSpawns(sessionId: string, runId: string): Promise<SpawnStatus[] | null> {
  const reply = await get(
    `/api/chat/spawns?session_id=${encodeURIComponent(sessionId)}&run_id=${encodeURIComponent(runId)}`,
  );
  return reply?.status === 200 ? parseSpawnStatuses(reply.body.children) : null;
}

/** `undefined` when the topic does not exist any more, `null` without an answer. */
export async function loadChild(id: string): Promise<ChildPage | null | undefined> {
  const reply = await get(`/api/chat/child?id=${encodeURIComponent(id)}`);
  if (reply?.status === 404) return undefined;
  return reply?.status === 200 ? parseChildPage(reply.body) : null;
}
const landed = (reply: Reply): boolean => reply?.status === 200 && reply.body.ok !== false;
export const markChildSeen = async (id: string): Promise<boolean> =>
  landed(await post("/api/chat/children/seen", { id }));
/** Both take the id of the instruction, not of the topic. */
export const stopDispatch = async (id: string): Promise<boolean> =>
  landed(await post("/api/chat/dispatch/stop", { id }));
export const retryDispatch = async (id: string): Promise<boolean> =>
  landed(await post("/api/chat/dispatch/retry", { id }, APPROVE_MS));

export async function loadHtmlView(query: HtmlQuery): Promise<HtmlPage | null> {
  const params = [
    `session=${encodeURIComponent(query.session)}`,
    `title=${encodeURIComponent(query.title)}`,
  ];
  if (query.at) params.push(`at=${encodeURIComponent(query.at)}`);
  if (query.durationMs !== undefined) params.push(`duration_ms=${Math.round(query.durationMs)}`);
  const reply = await get(`/api/html_view?${params.join("&")}`);
  return reply?.status === 200 ? parseHtmlPage(reply.body) : null;
}
