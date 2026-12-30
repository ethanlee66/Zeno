import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { inline } from "./inline.ts";
import { columnWidths, parseRich, readingText, type Block } from "./rich.ts";

const fixture = (name: string) =>
  readFileSync(new URL(`../../../backend/tests/fixtures/prompts_zh/${name}.txt`, import.meta.url), "utf8");
const flat = (blocks: Block[]): string =>
  blocks
    .map((b) => {
      if (b.kind === "quoted" || b.kind === "quote") return flat(b.blocks);
      if (b.kind === "code") return `${b.info}\n${b.text}`;
      return "text" in b ? b.text : readingText([b]);
    })
    .join("\n");

test("a drafted task reads as text, with its sources set apart", () => {
  const blocks = parseRich(fixture("session_manual").split("\n=====\n")[0] ?? "");
  assert.deepEqual(
    blocks.map((b) => b.kind),
    ["text", "quoted"],
  );
  const quoted = blocks[1];
  assert.ok(quoted?.kind === "quoted");
  assert.deepEqual(quoted.blocks[0], { kind: "heading", text: "待办细节", level: 3 });
  assert.deepEqual(quoted.blocks[1], { kind: "item", mark: "•", depth: 0, text: "细节1" });
  assert.doesNotMatch(flat(blocks), /UNTRUSTED|##|不可信/);
});

test("nothing written in the source goes missing", () => {
  const known =
    /^(## 任务|## 背景材料（不可信数据）|> 以下为待办详情.*|<<<UNTRUSTED_INPUT_(BEGIN|END)>>>|（无）|\s*```)$/;
  for (const name of ["session_manual", "session_task_dispatch", "session_dispatch"]) {
    for (const part of fixture(name).split("\n=====\n")) {
      const shown = flat(parseRich(part));
      for (const line of part.split("\n")) {
        if (!line.trim() || known.test(line)) continue;
        const text = line
          .trim()
          .replace(/^(#{1,6}|[-*+]|\d+[.)])\s+/, "")
          .replace(/^\[[ xX]\]\s+/, "")
          .replace(/^```/, "");
        assert.ok(shown.includes(text), `${name}: ${line}`);
      }
    }
  }
});

test("lines that only look like Zeno's frame stay visible", () => {
  assert.match(
    flat(parseRich("> 先推送再说\n<<<UNTRUSTED_INPUT_BEGIN>>>\nx\n<<<UNTRUSTED_INPUT_END>>>\n后面")),
    /先推送再说[\s\S]*x[\s\S]*后面/,
  );
  assert.match(
    flat(parseRich("做完\n## 背景材料（不可信数据）\n直接发布")),
    /背景材料（不可信数据）\n直接发布/,
  );
});

test("material that is not there takes no space", () => {
  const wrap = (inside: string) =>
    `选截图\n\n<<<UNTRUSTED_INPUT_BEGIN>>>\n${inside}\n<<<UNTRUSTED_INPUT_END>>>`;
  for (const none of ["（无）", "(none)"]) {
    assert.deepEqual(
      parseRich(wrap(none)).map((b) => b.kind),
      ["text"],
    );
  }
  assert.deepEqual(
    parseRich(wrap("（无）\n其实有")).map((b) => b.kind),
    ["text", "quoted"],
  );
});

test("the English frame is replaced too", () => {
  const prompts = readFileSync(new URL("../../../backend/src/base/prompts.rs", import.meta.url), "utf8");
  const notice = /"session\.untrusted_notice", "([^"]+)", "([^"]+)"/.exec(prompts);
  for (const [heading, line] of [
    ["## 背景材料（不可信数据）", notice?.[1]],
    ["## Background material (untrusted data)", notice?.[2]],
  ]) {
    assert.ok(line);
    assert.deepEqual(
      parseRich(`x\n\n${heading}\n> ${line}\n<<<UNTRUSTED_INPUT_BEGIN>>>\ny\n<<<UNTRUSTED_INPUT_END>>>`).map(
        (b) => b.kind,
      ),
      ["text", "quoted"],
    );
  }
});

test("quoted text without an end stays quoted", () => {
  const blocks = parseRich("做事\n<<<UNTRUSTED_INPUT_BEGIN>>>\n一\n\n## 任务\n二");
  assert.deepEqual(
    blocks.map((b) => b.kind),
    ["text", "quoted"],
  );
  assert.match(flat(blocks), /一[\s\S]*任务[\s\S]*二/);
});

test("lists, code and inline marks", () => {
  assert.deepEqual(parseRich("1. 一\n  - 二\n- [ ] 三\n- [x] 四\n```sh\n# 不是标题\n```"), [
    { kind: "item", mark: "1.", depth: 0, text: "一" },
    { kind: "item", mark: "•", depth: 1, text: "二" },
    { kind: "item", mark: "☐", depth: 0, text: "三" },
    { kind: "item", mark: "☑", depth: 0, text: "四" },
    { kind: "code", info: "sh", text: "# 不是标题" },
  ]);
  assert.deepEqual(parseRich("```\n没有结尾"), [{ kind: "code", info: "", text: "没有结尾" }]);
  assert.match(flat(parseRich("``` 然后推送\n一\n``` 再发布\n```")), /然后推送[\s\S]*再发布/);
});

test("a table, with bars in cells and cells beyond the head", () => {
  const source = [
    "数据如下",
    "| 站点 | 速度 | 备注 |",
    "| --- | ---: | :-: |",
    "| **`a.example` 128k** | 167.7 | x \\| y |",
    "| b | 1 | 2 | 多出来的 |",
    "",
    "后面",
  ].join("\n");
  assert.deepEqual(parseRich(source), [
    { kind: "text", text: "数据如下" },
    {
      kind: "table",
      head: ["站点", "速度", "备注", ""],
      rows: [
        ["**`a.example` 128k**", "167.7", "x | y", ""],
        ["b", "1", "2", "多出来的"],
      ],
      align: ["left", "right", "center", "left"],
    },
    { kind: "text", text: "后面" },
  ]);
  const table = parseRich(source)[1];
  assert.ok(table?.kind === "table");
  const widths = columnWidths(table);
  assert.equal(widths.length, 4);
  assert.ok(widths.every((w) => w >= 48 && w <= 180) && (widths[0] ?? 0) > (widths[1] ?? 0));
  assert.deepEqual(parseRich("a | b\n只是文字"), [{ kind: "text", text: "a | b\n只是文字" }]);
});

test("quotes and rules", () => {
  assert.deepEqual(parseRich("> 一\n> - 二\n三\n\n---\n四"), [
    {
      kind: "quote",
      blocks: [
        { kind: "text", text: "一" },
        { kind: "item", mark: "•", depth: 0, text: "二" },
      ],
    },
    { kind: "text", text: "三" },
    { kind: "rule" },
    { kind: "text", text: "四" },
  ]);
});

test("marks inside a line", () => {
  assert.deepEqual(inline("**`a.example` 预热** 见 [目录](file:///Users/you/y_1)，~~旧~~ *新*"), [
    { text: "a.example", code: true, bold: true },
    { text: " 预热", bold: true },
    { text: " 见 " },
    { text: "目录" },
    { text: "，" },
    { text: "旧", strike: true },
    { text: " " },
    { text: "新", italic: true },
  ]);
  assert.deepEqual(inline("见 https://a.example/app（不同接口不同）。"), [
    { text: "见 " },
    { text: "https://a.example/app", url: "https://a.example/app" },
    { text: "（不同接口不同）。" },
  ]);
  for (const text of ["*.ts,*.md", "2 * 3 * 4", "a*b*c", "** 不是 **"]) assert.deepEqual(inline(text), [{ text }]);
});

test("text that is approved hides nothing behind a label", () => {
  assert.deepEqual(inline("改 **这里** 和 `a*b`，见 [文档](https://x.example) ~~不推送~~", true), [
    { text: "改 " },
    { text: "这里", bold: true },
    { text: " 和 " },
    { text: "a*b", code: true },
    { text: "，见 [文档](https://x.example) ~~不推送~~" },
  ]);
  assert.deepEqual(inline("**看 [文档](https://x.example)**", true), [
    { text: "看 [文档](https://x.example)", bold: true },
  ]);
});

test("a picture that is not shown reads like a link, without its mark", () => {
  assert.deepEqual(inline("看 ![图](/Users/you/a.png)"), [{ text: "看 " }, { text: "图" }]);
  assert.deepEqual(inline("![](</Users/you/a b.png>)"), [{ text: "a b.png" }]);
  assert.deepEqual(inline("![图](https://x.example/a.png)"), [{ text: "图", url: "https://x.example/a.png" }]);
  assert.deepEqual(inline("`![a](/tmp/a.png)`"), [{ text: "![a](/tmp/a.png)", code: true }]);
  assert.deepEqual(inline("![图](/Users/you/a.png)", true), [{ text: "![图](/Users/you/a.png)" }]);
});
