import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToString } from "react-dom/server";
import { load } from "./load.mjs";

globalThis.fetch = async () => new Response("{}");
const { MarkdownBody } = await load("src/components/MarkdownBody.tsx");
const { TooltipProvider } = await load("src/components/ui/index.ts");
const { stripMarkdownToPlain } = await load("src/utils/richText.tsx");
const { historyToMessages, mergeReloaded, recordsToMessages } = await load("src/components/ask/askModelHelpers.ts");
const { setLocale } = await load("src/i18n/index.tsx");
globalThis.document ??= { documentElement: {} };
setLocale("en");

const A = "/Users/me/a.png", B = "/Users/me/b.png";
const stored = (list, pending = false) => ({ session: "s_abc", list, pending });
const both = stored([{ src: A, id: "1.png" }, { src: B, id: "2.png" }]);
const html = (markdown, props = {}) => renderToString(createElement(TooltipProvider, null, createElement(MarkdownBody, { markdown, ...props })));
const count = (s, part) => s.split(part).length - 1;
const text = (s) => s.replace(/<[^>]+>/g, "");
const chips = (s) => count(s, "group/file");

test("a stored picture is shown below its line", () => {
  const out = html(`Before ![Page](${A}) after`, { images: both });
  assert.match(out, /Before after.*<img src="\/api\/chat\/attachments\/s_abc\/1\.png"/s);
  assert.match(out, /aria-label="View image Page"/);
  assert.match(out, /<figcaption[^>]*>Page</);
  assert.equal(chips(out), 0);
});

test("a picture without words has no caption", () => {
  assert.doesNotMatch(html(`![](${A})`, { images: both }), /figcaption/);
});

test("pictures of one line and of picture-only paragraphs share a grid", () => {
  for (const md of [`Shots: [a](${A}) | [b](${B})`, `![a](${A})\n![b](${B})`, `![a](${A})\n\n![b](${B})`]) {
    const out = html(md, { images: both });
    assert.equal(count(out, "grid-cols-"), 1, md);
    assert.equal(count(out, "<img "), 2, md);
  }
  assert.equal(count(html(`![a](${A})\n\nText\n\n![b](${B})`, { images: both }), "grid-cols-"), 0);
});

test("marks and separators left around pictures are dropped", () => {
  assert.equal(text(html(`**![](${A})** | ![](${B})`, { images: both })), "");
});

test("pictures of list items and quotes stay inside them", () => {
  assert.match(html(`- One ![a](${A})\n- Two`, { images: both }), /<li[^>]*>(?:(?!<\/li>).)*<img .*<\/li><li/s);
  assert.match(html(`> ![a](${A})`, { images: both }), /<blockquote.*<img .*<\/blockquote>/s);
});

test("tables, headings, code, image export and other text keep the file chip", () => {
  for (const [md, props] of [[`| x | y |\n|---|---|\n| ![a](${A}) | 1 |`, { images: both }], [`## ![a](${A})`, { images: both }], [`![a](${A})`, {}]]) {
    const out = html(md, props);
    assert.equal(count(out, "<img "), 0, md);
    assert.equal(chips(out), 1, md);
    assert.doesNotMatch(text(out), /!/);
  }
  const plain = html(`![a](${A})`, { images: both, plain: true });
  assert.doesNotMatch(plain, /<img |<button/);
  assert.equal(text(plain), "a");
  assert.match(html(`\`\`\`\n![a](${A})\n\`\`\``, { images: both }), /<code>!\[a\]/);
});

test("a picture that is gone leaves a note and the file", () => {
  const out = html(`![a](${A})`, { images: stored([{ src: A, id: null }]) });
  assert.match(out, /Image expired/);
  assert.equal(chips(out), 1);
});

test("a picture that is not stored yet holds its place; afterwards its line stays as written", () => {
  const writing = html(`![a](${A})`, { images: stored([], true) });
  assert.match(writing, /role="img" aria-label="a"/);
  assert.equal(chips(writing) + count(writing, "<img "), 0);
  const md = `Shots: [a](${A}) | [b](/Users/me/c.png)`;
  assert.equal(html(md, { images: stored([{ src: "/Users/me/other.png", id: "3.png" }]) }), html(md));
});

test("image syntax for anything else is a link or a chip without the exclamation mark", () => {
  for (const images of [undefined, both]) {
    const remote = html("See ![shot](https://example.com/a.png)!", { images });
    assert.match(remote, /<a href="https:\/\/example\.com\/a\.png"/);
    assert.doesNotMatch(remote, /<img /);
    assert.equal(text(remote), "See shot!");
    assert.equal(text(html("![](https://example.com/a.png)", { images })), "https://example.com/a.png");
    const file = html("![Report](/Users/me/a.pdf)", { images });
    assert.equal(chips(file), 1);
    assert.equal(text(file), "Report");
  }
  assert.equal(stripMarkdownToPlain(`Done ![a](${A})`), "Done a");
});

test("messages read from the server keep their pictures", () => {
  const images = [{ src: A, id: "1.png" }];
  const record = { role: "assistant", content: "x", at: "2026-01-01T00:00:00Z", images };
  const session = { id: "s_abc", messages: [record] };
  assert.deepEqual(recordsToMessages(session)[0].images, images);
  assert.deepEqual(historyToMessages([record])[0].images, images);
  const shown = [{ id: "asst-1", role: "assistant", content: "x", at: "", status: "done", images }];
  assert.equal(mergeReloaded(shown, { ...session, messages: [{ ...record, images: [{ ...images[0] }] }] }, new Set())[0].images, images);
});
