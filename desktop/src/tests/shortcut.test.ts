import assert from "node:assert/strict";
import test from "node:test";
import { updateGlobalShortcut } from "../main/shortcut";

test("global shortcut re-registration", async (t) => {
  await t.test("unregisters previous accelerator and registers next", () => {
    const calls: string[] = [];
    const api = {
      register: (acc: string) => { calls.push(`reg:${acc}`); return true; },
      unregister: (acc: string) => { calls.push(`unreg:${acc}`); },
    };
    const next = updateGlobalShortcut(api, "CommandOrControl+Shift+J", "CommandOrControl+Shift+K", () => {});
    assert.equal(next, "CommandOrControl+Shift+K");
    assert.deepEqual(calls, ["unreg:CommandOrControl+Shift+J", "reg:CommandOrControl+Shift+K"]);
  });

  await t.test("rolls back to previous accelerator when next conflicts", () => {
    const calls: string[] = [];
    const api = {
      register: (acc: string) => {
        calls.push(`reg:${acc}`);
        return acc !== "CommandOrControl+Shift+L";
      },
      unregister: (acc: string) => { calls.push(`unreg:${acc}`); },
    };
    assert.throws(
      () => updateGlobalShortcut(api, "CommandOrControl+Shift+J", "CommandOrControl+Shift+L", () => {}),
      /Shortcut unavailable/,
    );
    assert.deepEqual(calls, [
      "unreg:CommandOrControl+Shift+J",
      "reg:CommandOrControl+Shift+L",
      "reg:CommandOrControl+Shift+J",
    ]);
  });

  await t.test("rejects malformed accelerator without touching current registration", () => {
    let touched = false;
    const api = {
      register: () => { touched = true; return true; },
      unregister: () => { touched = true; },
    };
    assert.throws(() => updateGlobalShortcut(api, "CommandOrControl+Shift+J", "K", () => {}), /Invalid/);
    assert.equal(touched, false);
  });
});
