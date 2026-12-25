import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const hv = await load("src/components/html-view/htmlViewDocument.ts");
const { draftWithReply } = await load("src/components/html-view/useReplyDraft.ts");

test("the network policy comes before anything of the page", () => {
  const doc = hv.buildHtmlViewDocument("<!doctype html><html><head><script>x()</script></head><body>hi</body></html>", ":root{}");
  const policy = doc.indexOf("default-src 'none'");
  assert.ok(policy > 0 && policy < doc.indexOf("<script>") && policy < doc.indexOf("x()"));
  assert.ok(!hv.HTML_VIEW_SANDBOX.includes("allow-same-origin"));
});

test("only well-formed messages of the page are read", () => {
  const parse = (zenoHtmlView, value) => hv.parseHtmlViewMessage({ zenoHtmlView, value });
  assert.deepEqual(parse("height", 812.2), { type: "height", height: 813 });
  assert.equal(parse("height", 1e9).height, 20_000);
  assert.deepEqual(parse("reply", "  选 B "), { type: "reply", text: "选 B" });
  assert.deepEqual(parse("open", "https://example.com/a"), { type: "open", url: "https://example.com/a" });
  for (const bad of [parse("height", "812"), parse("reply", "  "), parse("reply", { a: 1 }), parse("open", "javascript:alert(1)"), parse("eval", "x"), hv.parseHtmlViewMessage("reply"), hv.parseHtmlViewMessage(null)]) {
    assert.equal(bad, null);
  }
});

test("only a frame that fits its content turns vh into pixels", () => {
  const page = "<style>.a{height:calc(50vh - 10px);min-height:100dvh}</style><p style='top:.5vh'>use 100vh</p>";
  assert.ok(hv.buildHtmlViewDocument(page, "").endsWith(page));
  assert.ok(hv.buildHtmlViewDocument(page, "", 480).endsWith("<style>.a{height:calc(240px - 10px);min-height:480px}</style><p style='top:2.4px'>use 100vh</p>"));
});

test("a new pick replaces the last one and keeps what was typed", () => {
  assert.equal(draftWithReply("", "选 A", ""), "选 A");
  assert.equal(draftWithReply("选 A", "选 B", "选 A"), "选 B");
  assert.equal(draftWithReply("颜色再浅一点\n选 A", "选 B", "选 A"), "颜色再浅一点\n选 B");
  assert.equal(draftWithReply("选 A，但按钮大一点", "选 B", "选 A"), "选 A，但按钮大一点\n选 B");
  assert.equal(draftWithReply("我不想选 A", "选 B", "选 A"), "我不想选 A\n选 B");
});

test("the source view shortens embedded images", () => {
  assert.equal(hv.readableSource(`<img src="data:image/png;base64,${"A".repeat(500)}">`), '<img src="data:image/png;base64,…">');
});
