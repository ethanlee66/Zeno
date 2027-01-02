import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { addableRepos, crewNews, crewRows, edited, memberMark, leadMark, deliveriesOf, unsaved, withoutLook, withPatch, isComplete } = await load("src/components/ask/crews/crewRows.ts");

const member = (id, childId = "") => ({ id, name: id, kind: "build", duty: "", logo: "", child_id: childId });
const crew = (id, members) => ({ id, name: id, repo: "/code/sample", workspace: "side", brief: "", logo: "", members, chat_session: `s-${id}` });
const child = (id, state, of, more = {}) => ({ id, state, unseen: false, ...(of ? { member: { id: of, name: of, kind: "build", note: null, failed: false, ...more } } : {}) });
const lead = (id, children = [], ...deliveries) => ({ id: `s-${id}`, children, crew: { id, name: id, logo: "", deliveries } });
const DELIVERY = { repo: "web", member_id: "web", domain: "side", proposal_id: "p1", branch: "zeno/x", sent: null };

test("crews keep their order, and ordinary topics are not among them", () => {
  const sessions = [{ id: "plain", children: [] }, lead("b"), lead("a")];
  assert.deepEqual(crewRows(sessions, [crew("a", []), crew("b", [])]).map((r) => r.id), ["a", "b"]);
});

test("every member has a row, with its child topic once there is one", () => {
  const children = [child("c1", "running", "web"), child("c2", "completed")];
  const [row] = crewRows([lead("a", children)], [crew("a", [member("api"), member("web", "c1"), member("qa", "c9")])]);
  assert.deepEqual(row.members.map((m) => [m.id, m.childId, m.child?.state ?? null]), [["api", null, null], ["web", "c1", "running"], ["qa", "c9", null]]);
  assert.deepEqual(row.others.map((c) => c.id), ["c2"]);
});

test("before the crews are read, the members with a topic are shown", () => {
  const [row] = crewRows([lead("a", [child("c1", "running", "web")])], []);
  assert.equal(row.crew, null);
  assert.deepEqual(row.members.map((m) => m.childId), ["c1"]);
});

test("a member at rest says nothing", () => {
  assert.equal(memberMark(null), null);
  assert.equal(memberMark(child("c", "completed", "web")), null);
  assert.equal(memberMark(child("c", "stopped", "web")), null);
  assert.deepEqual(memberMark({ ...child("c", "completed", "web"), unseen: true }), { status: "result", text: null });
  assert.deepEqual(memberMark(child("c", "running", "web", { note: "again" })), { status: "running", text: "again" });
  assert.deepEqual(memberMark(child("c", "completed", "qa", { note: "no", failed: true })), { status: "failed", text: "no" });
});

test("the lead shows the owner's turn before any work", () => {
  const rowOf = (...states) => crewRows([lead("a", states.map((s, i) => child(`c${i}`, s, `m${i}`)))], [])[0];
  assert.equal(leadMark(rowOf("running", "needs_owner"), true), "needs_owner");
  assert.equal(leadMark(rowOf("running"), false), "running");
  assert.equal(leadMark(rowOf("completed"), true), "running");
  assert.equal(leadMark(rowOf("completed", "failed"), false), null);
});

test("a folded crew speaks of the member that matters most", () => {
  const said = (...children) => { const news = crewNews(crewRows([lead("a", children)], [])[0]); return news && [news.member.id, news.mark.status, news.mark.text]; };
  const done = child("c1", "completed", "web"), failed = child("c2", "completed", "qa", { note: "no", failed: true });
  assert.equal(said(done), null);
  assert.deepEqual(said(done, child("c3", "waiting", "doc"), failed), ["qa", "failed", "no"]);
  assert.deepEqual(said(failed, child("c3", "running", "doc")), ["doc", "running", null]);
  assert.deepEqual(said(child("c3", "running", "doc"), child("c4", "needs_owner", "api")), ["api", "needs_owner", null]);
});

test("a PR can be opened only when the server says so and nobody is at work", () => {
  const shown = (lead, streaming = false) => deliveriesOf(lead, streaming);
  assert.deepEqual(shown(lead("a", [child("c", "completed", "web")], DELIVERY)), [DELIVERY]);
  assert.deepEqual(shown(lead("a", [child("c", "completed", "web")])), []);
  assert.deepEqual(shown(lead("a", [child("c", "running", "web")], DELIVERY)), []);
  const sent = { ...DELIVERY, sent: { running: true, url: null } };
  assert.deepEqual(shown(lead("a", [child("c", "running", "web")], sent)), [sent]);
  assert.deepEqual(shown(lead("a", [], DELIVERY), true), []);
  assert.deepEqual(shown({ ...lead("a", [], DELIVERY), running: true }), []);
  assert.deepEqual(shown({ id: "plain" }), []);
  assert.deepEqual(shown(undefined), []);
});

test("one that only investigates hides no PR", () => {
  assert.deepEqual(deliveriesOf(lead("a", [child("c", "running", "ops", { kind: "look" })], DELIVERY), false), [DELIVERY]);
});

test("every repository of a job is handed over on its own", () => {
  const api = { ...DELIVERY, repo: "api", member_id: "api", proposal_id: "p2" }, sent = { ...DELIVERY, sent: { running: true, url: null } };
  assert.deepEqual(deliveriesOf(lead("a", [child("c", "running", "web")], api, sent), false), [api, sent], "the other one stays in view");
  assert.deepEqual(deliveriesOf(lead("a", [child("c", "running", "web"), child("c2", "running", "qa")], api, sent), false), [sent]);
});

test("only what differs from the saved crew is unsaved", () => {
  const saved = crew("a", [member("web", "c1"), member("qa")]);
  assert.equal(unsaved(saved, undefined), null);
  assert.equal(unsaved(saved, { name: "a ", members: { web: { name: "web" }, gone: { name: "x" } } }), null);
  assert.deepEqual(unsaved(saved, { name: "b", brief: "" }), { name: "b" });
  assert.equal(isComplete(withPatch(saved, { name: " " })), false);
  assert.equal(isComplete(withPatch(saved, { members: { web: { name: "" } } })), false);
  assert.equal(isComplete(crew("a", [])), true);
});

test("a field put back to what is saved is not touched any more", () => {
  const saved = crew("a", [member("web", "c1"), member("qa")]);
  const typed = edited(saved, edited(saved, undefined, { name: "b", members: { qa: null } }), { members: { web: { duty: "x" } } });
  assert.deepEqual(unsaved(saved, typed), { name: "b", members: [{ id: "web", duty: "x" }], remove: ["qa"] });
  const back = edited(saved, typed, { name: saved.name, members: { web: { duty: saved.members[0].duty } } });
  const learned = { ...saved, name: "c", members: [{ ...saved.members[0], duty: "api only" }, saved.members[1]] };
  assert.deepEqual(unsaved(learned, back), { remove: ["qa"] });
});

test("what a member learned meanwhile is not undone by saving its profile", () => {
  const patch = { members: { web: { name: "Web" }, qa: null } };
  const learned = crew("a", [{ ...member("web", "c1"), duty: "api only", kind: "check" }, member("qa"), member("new")]);
  assert.deepEqual(unsaved(learned, patch), { members: [{ id: "web", name: "Web" }], remove: ["qa"] });
});

test("a look saved on its own leaves the rest of what was typed", () => {
  const patch = { name: "b", logo: "x", brief: "new", members: { web: { name: "w", duty: "d" }, qa: null } };
  assert.deepEqual(withoutLook(patch, null), { brief: "new", members: patch.members });
  assert.deepEqual(withoutLook(patch, "web"), { ...patch, members: { web: { duty: "d" }, qa: null } });
  for (const id of ["qa", "gone"]) assert.equal(withoutLook(patch, id), patch);
});

test("the repositories of a crew are saved as one list, and only when they differ", () => {
  const one = crew("a", [member("web")]), two = { ...one, other_repos: ["/code/web", "/code/api"] };
  const added = edited(one, undefined, { other_repos: ["/code/web"] });
  assert.deepEqual(unsaved(one, added), { other_repos: ["/code/web"] });
  assert.deepEqual(withPatch(one, added).other_repos, ["/code/web"]);
  assert.equal(unsaved(one, edited(one, added, { other_repos: [] })), null, "a missing list is an empty one");
  assert.deepEqual(edited(two, { name: "b" }, { other_repos: ["/code/api", "/code/web"] }), { name: "b", members: {} }, "the order means nothing");
  assert.deepEqual(unsaved(two, { other_repos: [] }), { other_repos: [] });
});

test("only registered git repositories with a name of their own can be added", () => {
  const repo = (path, over = {}) => ({ name: path, path, exists: true, is_git: true, keywords: [], source: "registered", ...over });
  const all = [repo("/code/sample"), repo("/code/web"), repo("/old/Sample"), repo("/code/plain", { is_git: false }), repo("/code/found", { source: "sources_scan" }), repo("/code/gone", { exists: false })];
  const paths = (crew) => addableRepos(crew, all).map((r) => r.path);
  assert.deepEqual(paths(crew("a", [])), ["/code/web"]);
  assert.deepEqual(paths({ ...crew("a", []), other_repos: ["/code/web"] }), []);
  assert.deepEqual(addableRepos({ ...crew("a", []), other_repos: Array.from({ length: 7 }, (_, i) => `/r/${i}`) }, all), []);
});
