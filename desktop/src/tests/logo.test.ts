import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { keepLogo, keptLogo } from "../main/logo";

const PNG = `data:image/png;base64,${Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3]).toString("base64")}`;

test("a chosen logo is kept until the standard one is chosen again", (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-logo-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  assert.equal(keptLogo(dir), null);
  assert.equal(keepLogo(dir, { app: PNG, tray: PNG }), true);
  assert.equal(fs.readFileSync(keptLogo(dir)!.tray).length, 11);

  for (const bad of [undefined, "x", {}, { app: PNG }, { app: PNG, tray: "data:image/svg+xml,<svg/>" }, { app: PNG, tray: "data:image/png;base64,AAAA" }]) {
    assert.equal(keepLogo(dir, bad), false);
  }
  assert.notEqual(keptLogo(dir), null, "what cannot be used leaves the chosen logo alone");

  assert.equal(keepLogo(dir, null), true);
  assert.equal(keptLogo(dir), null);
  assert.equal(keepLogo(dir, null), true);
});
