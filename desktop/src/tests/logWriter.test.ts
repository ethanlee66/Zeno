import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, it } from "node:test";
import { BoundedLogWriter } from "../main/logWriter";

async function withLog(fn: (file: string) => Promise<void>): Promise<void> {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-log-"));
  try { await fn(path.join(dir, "logs", "service.log")); } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}
const read = (file: string) => fs.readFileSync(file, "utf8");
const line = (i: number) => `line ${String(i).padStart(4, "0")}\n`;
async function until(ok: () => boolean): Promise<void> {
  for (let i = 0; i < 200 && !ok(); i++) await new Promise((r) => { setTimeout(r, 10); });
  assert.ok(ok(), "timed out");
}

describe("BoundedLogWriter", () => {
  it("keeps the order and the last lines, also when closed in the middle of a rotation", () => withLog(async (file) => {
    const log = new BoundedLogWriter(file, 1000, 400);
    for (let i = 0; i < 500; i++) {
      log.write(line(i));
      if (i % 50 === 0) await new Promise((r) => { setImmediate(r); });
    }
    log.write("final error\n");
    await log.close();
    const text = read(file);
    assert.ok(text.length <= 1000, `${text.length} bytes`);
    assert.ok(text.endsWith(`${line(498)}${line(499)}final error\n`), text.slice(-60));
    log.write("after close\n");
    assert.equal(read(file), text);
  }));

  it("creates the file again after it was deleted", () => withLog(async (file) => {
    const log = new BoundedLogWriter(file, 1000, 400);
    log.write("one\n");
    await until(() => fs.existsSync(file) && read(file) === "one\n");
    fs.rmSync(file);
    log.write("two\n");
    await log.close();
    assert.equal(read(file), "two\n");
  }));

  it("counts from the real size after the file was emptied by someone else", () => withLog(async (file) => {
    const log = new BoundedLogWriter(file, 100, 40);
    log.write("x".repeat(90));
    await until(() => fs.existsSync(file) && read(file).length === 90);
    fs.truncateSync(file);
    for (const c of ["a", "b", "c"]) log.write(c.repeat(20));
    await log.close();
    assert.equal(read(file), "a".repeat(20) + "b".repeat(20) + "c".repeat(20));
  }));

  it("survives a path that cannot be written", () => withLog(async (file) => {
    fs.mkdirSync(file, { recursive: true });
    const log = new BoundedLogWriter(file, 100, 40);
    log.write("lost\n");
    await log.close();
  }));
});
