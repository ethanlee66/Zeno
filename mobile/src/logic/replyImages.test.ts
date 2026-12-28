import assert from "node:assert/strict";
import { test } from "node:test";
import { fileName } from "./inline.ts";
import { sameImages, shownLine, withPictures, type ReplyImages } from "./replyImages.ts";
import { parseRich } from "./rich.ts";

const stored = (list: ReplyImages["list"], pending = false): ReplyImages => ({ session: "main", list, pending });
const a = { src: "/tmp/a.png", id: "1.png" };
const gone = { src: "/tmp/b.png", id: null };
const A = "![a](/tmp/a.png)";
const B = "[b](/tmp/b.png)";
const shape = (text: string, images: ReplyImages) =>
  withPictures(parseRich(text), images).map((b) => {
    if (b.kind === "pictures") return b.images.map((i) => i.alt);
    return "text" in b ? b.text : b.kind;
  });

test("pictures stand below their line; lines with nothing else stand together", () => {
  const all = stored([a, gone]);
  assert.deepEqual(shape(`One\n截图：${B}\nTwo`, all), ["One\n截图：", ["b"], "Two"]);
  assert.deepEqual(shape(`${A}\n${B}\n\n${A}\n\nEnd`, all), [["a", "b", "a"], "End"]);
  assert.deepEqual(shape(`${A}\nText\n${B}`, all), [["a"], "Text", ["b"]]);
});

test("headings, tables, code and list items are left as they are here", () => {
  const text = `# ${A}\n\n- ${A}\n\n| x |\n| --- |\n| ${A} |\n\n\`\`\`\n${A}\n\`\`\``;
  assert.deepEqual(withPictures(parseRich(text), stored([a])), parseRich(text));
});

test("what will not come stays in the text; while the reply is written there is a place for it", () => {
  assert.deepEqual(shape(`Shot: ${B}`, stored([])), [`Shot: ${B}`]);
  assert.deepEqual(shape(`Shot: ${B}`, stored([], true)), ["Shot:", ["b"]]);
  assert.deepEqual(shownLine(`${A} | ![b](/tmp/b.png)`, stored([a])), { text: "b", images: [{ alt: "a", src: "/tmp/a.png" }] });
});

test("marks that stood around pictures go with them", () => {
  assert.equal(shownLine(`**${A}**`, stored([a]))?.text, "");
  assert.equal(shownLine(`${A} | ${A}`, stored([a]))?.text, "");
});

test("the name of the file, for the phone's other apps", () => {
  assert.equal(fileName("file:///Users/me/%E5%9B%BE%201.webp"), "图 1.webp");
  assert.equal(fileName("C:\\shots\\a.png"), "a.png");
  assert.equal(fileName("/tmp/100%.png"), "100%.png");
});

test("images are the same as long as nothing new is known", () => {
  assert.ok(sameImages(stored([{ ...a }]), stored([{ ...a }])));
  assert.ok(!sameImages(stored([a]), stored([{ ...a, id: null }])));
  assert.ok(!sameImages(stored([a]), undefined));
});
