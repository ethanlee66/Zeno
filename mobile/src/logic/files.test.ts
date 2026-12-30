import assert from "node:assert/strict";
import { test } from "node:test";
import { Tray, attachmentPath, parseInputs, checkFile, parseAttachments, sizeText, type Picked, type TrayWire } from "./files.ts";
import type { Reply } from "./results.ts";

const MB = 1024 * 1024;
const file = (name: string, type = "", size: number | null = 10): Picked => ({ uri: `content://${name}`, name, type, size });
const tick = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};
const stored = (id: string, name = id, kind = "file"): Reply => ({
  status: 200,
  body: { ok: true, attachment: { id, name, size: 10, kind } },
});

test("stored files are read defensively", () => {
  assert.deepEqual(parseAttachments([{ id: "a.png", name: "图.png", size: 3 }, { id: "b.pdf", kind: "file", size: "x" }, { name: "c" }, {}, null]), [
    { id: "a.png", name: "图.png", size: 3, kind: "image" },
    { id: "b.pdf", name: "b.pdf", size: null, kind: "file" },
    { id: "", name: "c", size: null, kind: "file" },
  ]);
  assert.deepEqual(parseAttachments("x"), []);
  const [a, , c] = parseAttachments([{ id: "a.png" }, { id: "b" }, { name: "c" }]);
  assert.equal(a && attachmentPath("s_1", a), "/api/chat/attachments/s_1/a.png");
  assert.equal(a && attachmentPath("", a), null);
  assert.equal(c && attachmentPath("s_1", c), null);
});

test("what the computer takes, and which pictures become a smaller JPEG", () => {
  const image = (shrink: boolean) => ({ kind: "image", shrink });
  assert.deepEqual(checkFile(file("a.png", "image/png")), image(false));
  assert.deepEqual(checkFile(file("a.JPG")), image(false));
  assert.deepEqual(checkFile(file("a.jpg", "image/jpeg", 5 * MB + 1)), image(true));
  assert.deepEqual(checkFile(file("a.jpg", "image/jpeg", null)), image(true));
  assert.deepEqual(checkFile(file("a.heic", "image/heic")), image(true));
  assert.deepEqual(checkFile(file("a.heic")), image(true));
  assert.deepEqual(checkFile(file("a.gif", "image/gif", 6 * MB)), { refused: "gifTooBig" });
  assert.deepEqual(checkFile(file("a.svg", "image/svg+xml")), { refused: "unsupported" });
  assert.deepEqual(checkFile(file("a.pdf", "application/pdf", 20 * MB)), { kind: "file", shrink: false });
  assert.deepEqual(checkFile(file("a.pdf", "application/pdf", 20 * MB + 1)), { refused: "fileTooBig" });
  assert.deepEqual(checkFile(file("a.ts", "video/mp2t")), { kind: "file", shrink: false });
  assert.deepEqual(checkFile(file("a.doc")), { refused: "oldOffice" });
  assert.deepEqual(checkFile(file("a.zip")), { refused: "unsupported" });
  assert.deepEqual(checkFile(file(".md")), { refused: "unsupported" });
  assert.deepEqual(checkFile(file("a.md", "", 0)), { refused: "empty" });
});

test("sizes read like a person would say them", () => {
  assert.deepEqual([12, 2048, 1.5 * MB].map(sizeText), ["12 B", "2 KB", "1.5 MB"]);
});

function rig(upload: TrayWire["upload"], shrink: TrayWire["shrink"] = async () => null) {
  const uploads: string[] = [];
  const tray = new Tray("s_1", {
    upload: (session, uri, name) => {
      uploads.push(`${session} ${uri} ${name}`);
      return upload(session, uri, name);
    },
    shrink,
  });
  return { tray, uploads };
}

test("a file goes up at once and the message names it", async () => {
  const { tray, uploads } = rig(async () => stored("1.md", "a.md"));
  tray.add([file("a.md")]);
  assert.deepEqual([tray.canSend, tray.state.items[0]?.state], [false, "loading"]);
  await tick();
  assert.deepEqual(uploads, ["s_1 content://a.md a.md"]);
  assert.equal(tray.canSend, true);
  assert.deepEqual(tray.take(), [{ id: "1.md", name: "a.md", size: 10, kind: "file" }]);
  assert.deepEqual(tray.state.items, []);
});

test("a large picture is made smaller once, also when it is sent again", async () => {
  let shrunk = 0;
  const answers: Reply[] = [null, stored("1.jpg", "a.jpg", "image")];
  const { tray, uploads } = rig(
    async () => answers.shift() ?? null,
    async () => ({ uri: `file://small${++shrunk}`, size: 9 }),
  );
  tray.add([file("a.heic", "image/heic")]);
  await tick();
  const [item] = tray.state.items;
  assert.deepEqual([item?.state, item?.canRetry, tray.canSend], ["failed", true, false]);
  tray.retry(item?.key ?? "");
  await tick();
  assert.deepEqual(uploads, ["s_1 file://small1 a.jpg", "s_1 file://small1 a.jpg"]);
  assert.equal(tray.state.items[0]?.state, "ready");
});

test("a refused file says why and can only be removed", async () => {
  const { tray } = rig(async () => ({ status: 400, body: { error: "损坏" } }));
  tray.add([file("a.pdf"), file("b.heic", "image/heic")]);
  await tick();
  assert.deepEqual(tray.state.items.map((i) => [i.state, i.detail, i.canRetry]), [["failed", "损坏", false], ["failed", "", false]]);
  for (const i of tray.state.items) tray.remove(i.key);
  assert.equal(tray.canSend, true);
});

test("many images and files can be attached without a count cap", async () => {
  const { tray } = rig(async (_s, _u, name) => stored(name));
  tray.add([1, 2, 3, 4, 5].map((n) => file(`${n}.png`, "image/png")));
  assert.deepEqual([tray.state.items.length, tray.state.refused], [5, null]);
  tray.add([file("a.md"), file("b.md"), file("c.md")]);
  assert.deepEqual([tray.state.items.length, tray.state.refused], [8, null]);
});

test("files of a message that did not go out come back, each once", async () => {
  const { tray } = rig(async () => stored("1.md"));
  tray.add([file("a.md")]);
  await tick();
  const files = tray.take();
  tray.giveBack(files);
  tray.giveBack(files);
  assert.deepEqual([tray.state.items.length, tray.canSend, tray.take()], [1, true, files]);
  tray.giveBack([1, 2, 3, 4, 5, 6, 7].map((n) => ({ id: `${n}.md`, name: "", size: 1, kind: "file" as const })));
  assert.deepEqual([tray.canSend, tray.state.refused], [true, null]);
});

test("a file removed while it goes up stays away", async () => {
  const { tray } = rig(async () => stored("1.md"));
  tray.add([file("a.md")]);
  tray.remove(tray.state.items[0]?.key ?? "");
  await tick();
  assert.deepEqual(tray.state.items, []);
});

test("files of a task: those from a chat can be opened, the others only have a name", () => {
  const files = parseInputs(
    [
      { kind: "chat_attachment", session: "main", id: "1.png", name: "a.png", size: 5 },
      { kind: "source_attachment", attachment_id: "9", name: "mail.pdf" },
      { session: "main", id: "2.md" },
      { path: "/x" },
    ],
    [null, null, "b.md"],
  );
  assert.deepEqual(files, [
    { id: "1.png", name: "a.png", size: 5, kind: "image", session: "main" },
    { id: "", name: "mail.pdf", size: null, kind: "file" },
    { id: "2.md", name: "b.md", size: null, kind: "file", session: "main" },
  ]);
  assert.deepEqual(files.map((f) => attachmentPath("rs-1", f)), [
    "/api/chat/attachments/main/1.png",
    null,
    "/api/chat/attachments/main/2.md",
  ]);
});
