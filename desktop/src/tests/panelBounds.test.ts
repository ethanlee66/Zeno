import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { panelBounds } from "../main/panelBounds";

describe("tray panel placement", () => {
  const area = { x: 0, y: 25, width: 1440, height: 875 };
  const icon = (x: number) => ({ x, y: 0, width: 30, height: 25 });
  const size = { width: 324, height: 400 };

  it("hangs centred under the icon", () => {
    assert.deepEqual(panelBounds(icon(1000), area, size), { x: 853, y: 31, width: 324, height: 400 });
  });

  it("stays on the display of the icon", () => {
    assert.equal(panelBounds(icon(1420), area, size).x, 1440 - 8 - 324);
    assert.equal(panelBounds(icon(0), area, size).x, 8);
    const second = { x: -1920, y: -175, width: 1920, height: 1055 };
    assert.deepEqual(panelBounds({ x: -40, y: -200, width: 30, height: 25 }, second, size), { x: -332, y: -169, width: 324, height: 400 });
  });

  it("keeps its top edge while the height changes, and ends above the lower edge", () => {
    const tall = panelBounds(icon(1000), area, { ...size, height: 5000 });
    assert.deepEqual([tall.y, tall.height], [31, 875 - 16]);
    assert.ok(tall.y + tall.height <= area.y + area.height - 8);
    assert.equal(panelBounds(icon(1000), area, { ...size, height: 10 }).y, tall.y);
  });
});
