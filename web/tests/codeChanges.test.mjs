import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

globalThis.window ??= { localStorage: { getItem: () => null, setItem() {} } };
globalThis.document ??= { documentElement: {} };
const { changesTotals, diffRows, fileKey, openAtFirst, pickApp, splitPath } = await load("src/components/changes/codeChanges.ts");
const api = await load("src/api.ts");
const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

const file = (path, over = {}) => ({ path, old_path: null, status: "modified", additions: 3, deletions: 1, uncommitted: false, view: "text", ...over });
const repo = (id, files, over = {}) => ({ id, name: id, branch: "b", target: "main", additions: 3, deletions: 1, uncommitted: 0, total_files: files.length, files, ...over });

test("totals count every file, also those that are not listed", () => {
  assert.deepEqual(changesTotals([repo("a", [file("x")], { total_files: 600 }), repo("b", [file("y")])]), { files: 601, additions: 6, deletions: 2 });
  assert.deepEqual(changesTotals([]), { files: 0, additions: 0, deletions: 0 });
});

test("the first readable file starts open unless it is long", () => {
  const image = file("a.png", { view: "binary", additions: null, deletions: null });
  const a = repo("a", [image]), b = repo("b", [file("x", { additions: 150, deletions: 50 }), file("y")]);
  assert.deepEqual(openAtFirst([a, b]), [fileKey("b", b.files[0])]);
  assert.deepEqual(openAtFirst([repo("a", [file("x", { additions: 151, deletions: 50 }), file("y")])]), []);
  assert.deepEqual(openAtFirst([a]), []);
});

test("a path splits into its folder and its name", () => {
  assert.deepEqual(splitPath("a/b/c.rs"), { dir: "a/b/", name: "c.rs" });
  assert.deepEqual(splitPath("c.rs"), { dir: "", name: "c.rs" });
});

test("the last app is used while it exists, else an editor, else the first", () => {
  const folder = { id: "finder", name: "Finder", kind: "folder" }, cursor = { id: "cursor", name: "Cursor", kind: "editor" };
  assert.equal(pickApp([folder, cursor], "finder"), folder);
  assert.equal(pickApp([folder, cursor], "gone"), cursor);
  assert.equal(pickApp([folder], ""), folder);
  assert.equal(pickApp([], "cursor"), undefined);
});

test("diff rows carry line numbers and the unchanged lines left out", () => {
  const rows = diffRows([
    { old_start: 4, new_start: 4, heading: "fn a", lines: [[" ", "a"], ["-", "b"], ["+", "c"], ["+", "d"]] },
    { old_start: 10, new_start: 11, heading: "", lines: [["-", "e"]] },
  ]);
  assert.deepEqual(rows, [
    { kind: "gap", hidden: 3, heading: "fn a" },
    { kind: "line", sign: " ", old: 4, new: 4, text: "a" },
    { kind: "line", sign: "-", old: 5, new: null, text: "b" },
    { kind: "line", sign: "+", old: null, new: 5, text: "c" },
    { kind: "line", sign: "+", old: null, new: 6, text: "d" },
    { kind: "gap", hidden: 4, heading: "" },
    { kind: "line", sign: "-", old: 10, new: null, text: "e" },
  ]);
});

test("new and deleted files have no gap at the top", () => {
  assert.deepEqual(diffRows([{ old_start: 0, new_start: 1, heading: "", lines: [["+", "a"]] }]), [{ kind: "line", sign: "+", old: null, new: 1, text: "a" }]);
  assert.deepEqual(diffRows([{ old_start: 1, new_start: 0, heading: "", lines: [["-", "a"]] }]), [{ kind: "line", sign: "-", old: 1, new: null, text: "a" }]);
});

test("requests name the session and never a directory", async () => {
  const calls = [];
  globalThis.fetch = async (url, init) => {
    calls.push([String(url), init?.body ? JSON.parse(init.body) : null]);
    return new Response(JSON.stringify({ ok: true, repos: [], apps: [], hunks: [] }));
  };
  await api.fetchCodeChanges({ domain: "work", todoId: "t1" });
  await api.fetchFileDiff({ domain: "work", proposalId: "p1" }, { repo: "r1", base: "abc", end: null, path: "a b/c&d.rs", oldPath: null });
  await api.fetchFileDiff({ domain: "work", todoId: "t1" }, { repo: "r1", base: "abc", end: "def", path: "new", oldPath: "old" });
  await api.openChangedRepo({ domain: "work", todoId: "t1" }, "r1", "cursor");
  assert.deepEqual(calls, [
    ["/api/sessions/changes?domain=work&todo_id=t1", null],
    ["/api/sessions/changes/file?domain=work&proposal_id=p1&repo=r1&base=abc&path=a+b%2Fc%26d.rs", null],
    ["/api/sessions/changes/file?domain=work&todo_id=t1&repo=r1&base=abc&path=new&end=def&old_path=old", null],
    ["/api/sessions/changes/open", { domain: "work", todo_id: "t1", repo: "r1", app: "cursor" }],
  ]);
});
