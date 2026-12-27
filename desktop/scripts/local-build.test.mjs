import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { assertLocalBuild, localBuilderArgs } from "./local-build.mjs";

test("an app installed from source is always marked as a local build", () => {
  for (const adhoc of [true, false]) assert.ok(localBuilderArgs(adhoc).includes("-c.extraMetadata.zenoLocalBuild=true"));
  const installer = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "install-macos.mjs"), "utf-8");
  const packaged = installer.match(/"electron-builder"\), [^\n]*/g);
  assert.equal(packaged.length, 2);
  for (const call of packaged) assert.match(call, /localBuilderArgs\(adhoc\)/);
  assert.ok(installer.indexOf("assertLocalBuild(builtApp)") < installer.indexOf("fs.rmSync(TARGET_APP"), "checked before the installed app is replaced");
});

test("an app without the mark is not installed", () => {
  const app = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-local-build-"));
  try {
    const resources = path.join(app, "Contents", "Resources");
    fs.mkdirSync(resources, { recursive: true });
    const pack = (meta) => fs.writeFileSync(path.join(resources, "app.asar"), `\0\x04header"zenoLocalBuild"${JSON.stringify(meta, null, 2)}`);
    pack({ name: "zeno-desktop" });
    assert.throws(() => assertLocalBuild(app), /not marked as a local build/);
    pack({ name: "zeno-desktop", zenoLocalBuild: true });
    assertLocalBuild(app);
  } finally {
    fs.rmSync(app, { recursive: true, force: true });
  }
});
