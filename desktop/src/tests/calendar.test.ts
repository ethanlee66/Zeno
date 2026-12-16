import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { calendarHelperPath, parseCalendarHelperOutput } from "../main/calendar";

describe("calendar helper", () => {
  it("resolves the helper inside the workspace or bundled bin directory", () => {
    assert.equal(calendarHelperPath("/w"), path.join("/w", "desktop", "native", "bin", "zeno-calendar"));
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-cal-"));
    try {
      const bundled = path.join(dir, "bin", "zeno-calendar");
      fs.mkdirSync(path.dirname(bundled), { recursive: true });
      fs.writeFileSync(bundled, "");
      assert.equal(calendarHelperPath(dir), bundled);
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
  it("parses status JSON", () => {
    assert.deepEqual(parseCalendarHelperOutput('{"ok":true,"permission":"granted"}\n'), { ok: true, permission: "granted" });
  });
  it("keeps handled errors and normalizes unknown permissions", () => {
    assert.deepEqual(parseCalendarHelperOutput('{"error":"nope","ok":false,"permission":"weird"}'), {
      ok: false, permission: "unknown", error: "nope",
    });
  });
  it("reports unparsable output", () => {
    const res = parseCalendarHelperOutput("garbage");
    assert.equal(res.ok, false);
    assert.equal(res.permission, "unknown");
  });
});
