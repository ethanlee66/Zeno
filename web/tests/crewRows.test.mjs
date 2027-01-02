import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { crewNews, crewRows, edited, memberMark, leadMark, deliveryOf, unsaved, withoutLook, withPatch, isComplete } = await load("src/components/ask/crews/crewRows.ts");

const member = (id, childId = "") => ({ id, name: id, kind: "build", duty: "", logo: "", child_id: childId });
const crew = (id, members) => ({ id, name: id, repo: "/code/sample", workspace: "side", brief: "", logo: "", members, chat_session: `s-${id}` });
const child = (id, state, of, more = {}) => ({ id, state, unseen: false, ...(of ? { member: { id: of, name: of, kind: "build", note: null, failed: false, ...more } } : {}) });
const lead = (id, children = [], delivery = null) => ({ id: `s-${id}`, children, crew: { id, name: id, logo: "", delivery } });
const DELIVERY = { member_id: "web", domain: "side", proposal_id: "p1", branch: "zeno/x", sent: null };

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
  assert.equal(deliveryOf(lead("a", [child("c", "completed", "web")], DELIVERY), false), DELIVERY);
  assert.equal(deliveryOf(lead("a", [child("c", "completed", "web")]), false), null);
  assert.equal(deliveryOf(lead("a", [child("c", "running", "web")], DELIVERY), false), null);
  const sent = { ...DELIVERY, sent: { running: true, url: null } };
  assert.equal(deliveryOf(lead("a", [child("c", "running", "web")], sent), false), sent);
  assert.equal(deliveryOf(lead("a", [], DELIVERY), true), null);
  assert.equal(deliveryOf({ ...lead("a", [], DELIVERY), running: true }, false), null);
  assert.equal(deliveryOf({ id: "plain" }, false), null);
  assert.equal(deliveryOf(undefined, false), null);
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
