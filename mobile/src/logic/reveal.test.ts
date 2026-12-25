import assert from "node:assert/strict";
import { test } from "node:test";
import { keptShown, nextShown } from "./reveal.ts";

test("text is shown bit by bit and always completely in the end", () => {
  const text = "一二三四五六七八九十".repeat(20);
  let shown = 0;
  let steps = 0;
  while (shown < text.length) {
    const next = nextShown(text, shown, 32);
    assert.ok(next > shown);
    shown = next;
    steps++;
  }
  assert.equal(shown, text.length);
  assert.ok(steps > 8 && steps < 120, String(steps));
});

test("a character of two units is never cut", () => {
  const text = "a😀😀😀😀b";
  for (let shown = 0; shown < text.length; ) {
    shown = nextShown(text, shown, 1);
    assert.ok(text.slice(0, shown).isWellFormed(), String(shown));
  }
});

test("a longer version goes on, another text is shown at once", () => {
  assert.equal(keptShown("你好", "你好，世界", 2), 2);
  assert.equal(keptShown("你好", "再见，世界", 2), 5);
  assert.equal(keptShown("你好，世界", "你好", 5), 2);
});
