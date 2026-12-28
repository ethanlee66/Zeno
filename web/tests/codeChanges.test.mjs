import assert from "node:assert/strict";
import { afterEach, test } from "node:test";
import { load } from "./load.mjs";

globalThis.window ??= { localStorage: { getItem: () => null, setItem() {} } };
globalThis.document ??= { documentElement: {} };
const { diffRows, filterFiles, openRows, pickApp, splitPath, treeRows } = await load("src/changes/files.ts");
const { changesTotals } = await load("src/components/changes/totals.ts");
const { openChangesWindow, scopeFromQuery, scopeQuery } = await load("src/components/changes/changesWindow.ts");
const api = await load("src/api.ts");
const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

const file = (path, over = {}) => ({ path, old_path: null, status: "modified", additions: 3, deletions: 1, uncommitted: false, view: "text", ...over });
const repo = (id, files, over = {}) => ({ id, name: id, branch: "b", target: "main", additions: 3, deletions: 1, uncommitted: 0, total_files: files.length, files, ...over });

test("totals count every file, also those that are not listed", () => {
  assert.deepEqual(changesTotals([repo("a", [file("x")], { total_files: 600 }), repo("b", [file("y")])]), { files: 601, additions: 6, deletions: 2 });
  assert.deepEqual(changesTotals([]), { files: 0, additions: 0, deletions: 0 });
});

/** Rows as text: folders end with a slash, two spaces per level. */
const drawn = (rows) => rows.map((r) => `${"  ".repeat(r.depth)}${r.name}${r.kind === "folder" ? "/" : ""}`);

test("files are listed by folder, and a folder that only holds another one shares its row", () => {
  const files = ["README.md", "a/b/c/one.rs", "a/b/c/two.rs", "a/b/d/e/three.rs", "z.txt"].map((path) => file(path));
  assert.deepEqual(drawn(treeRows(files)), ["a/b/", "  c/", "    one.rs", "    two.rs", "  d/e/", "    three.rs", "README.md", "z.txt"]);
  assert.deepEqual(treeRows(files).filter((r) => r.kind === "folder").map((r) => r.path), ["a/b/", "a/b/c/", "a/b/d/e/"]);
  const closing = (...folders) => drawn(openRows(treeRows(files), (folder) => folders.includes(folder)));
  assert.deepEqual(closing("a/b/c/"), ["a/b/", "  c/", "  d/e/", "    three.rs", "README.md", "z.txt"]);
  assert.deepEqual(closing("a/b/", "a/b/d/e/"), ["a/b/", "README.md", "z.txt"]);
  assert.deepEqual(closing(), drawn(treeRows(files)));
  assert.deepEqual(treeRows([]), []);
});

test("the filter takes every word anywhere in the path, also in the old one", () => {
  const files = [file("web/src/App.tsx"), file("backend/src/app.rs"), file("new.rs", { old_path: "backend/old.rs" })];
  const found = (query) => filterFiles(files, query).map((f) => f.path);
  assert.deepEqual(found("APP"), ["web/src/App.tsx", "backend/src/app.rs"]);
  assert.deepEqual(found("app back"), ["backend/src/app.rs"]);
  assert.deepEqual(found("old"), ["new.rs"]);
  assert.equal(filterFiles(files, "  "), files);
});

test("the changes window gets the session in its address and nothing else", async () => {
  const todo = { domain: "work", todoId: "t 1&x" }, topic = { domain: "work", proposalId: "p1" };
  assert.deepEqual([todo, topic].map((scope) => scopeFromQuery(scopeQuery(scope))), [todo, topic]);
  assert.equal(scopeFromQuery(""), null);
  assert.equal(scopeFromQuery("domain=work"), null);

  const opened = [];
  window.zenoDesktop = { openChangesWindow: async (page) => { opened.push(page); return { ok: true }; } };
  assert.equal(await openChangesWindow(topic, "Fix 100%"), true);
  window.zenoDesktop.openChangesWindow = async () => { throw new Error("no handler"); };
  assert.equal(await openChangesWindow(topic, "Fix"), false);
  delete window.zenoDesktop;
  window.open = (url, name) => { opened.push([url, name]); return null; };
  assert.equal(await openChangesWindow(topic, "Fix 100%"), false, "blocked by the browser");
  assert.deepEqual(opened, [{ query: "domain=work&proposal_id=p1", title: "Fix 100%" }, ["/changes.html?domain=work&proposal_id=p1#Fix%20100%25", "zeno-changes"]]);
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
