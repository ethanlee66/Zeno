import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { proxyStatus } = await load("src/components/settings/proxyStatus.ts");
const { tr } = await load("src/i18n/index.tsx");

const tn = tr().settings.general.network;
const SAVED = "http://127.0.0.1:8080";
const SYSTEM = "http://127.0.0.1:7897";
const show = (configured, proxy, system_proxy = null) => proxyStatus(configured, { proxy, system_proxy }, tn);
const using = (source, url, reachable = true) => ({ source, url, reachable });

test("a saved proxy that works needs no explanation", () => {
  assert.deepEqual(show(SAVED, using("config", SAVED), SYSTEM), { tone: "success", text: tn.proxyReachable });
});

test("an unreachable saved proxy says what is used instead", () => {
  assert.deepEqual(show(SAVED, using("system", SYSTEM), SYSTEM), { tone: "warn", text: tn.proxyUnreachable, hint: tn.proxyFallbackSystemHint(SYSTEM) });
  assert.deepEqual(show(SAVED, null), { tone: "warn", text: tn.proxyUnreachable, hint: tn.proxyFallbackDirectHint });
});

test("an environment proxy is named even when an address is saved", () => {
  assert.equal(show("", using("env", SYSTEM), SYSTEM).hint, tn.proxyEnvHint(SYSTEM));
  assert.equal(show(SAVED, using("env", SYSTEM)).hint, tn.proxyEnvOverridesHint(SYSTEM));
  assert.deepEqual([show("", using("env", SYSTEM, false)).tone, show("", using("env", SYSTEM, false)).text], ["warn", tn.proxyEnvUnreachable]);
});

test("without a saved proxy the system one is followed, or the connection is direct", () => {
  assert.equal(show("", using("system", SYSTEM), SYSTEM).text, tn.proxySystemActive);
  assert.equal(show("", null, SYSTEM).hint, tn.proxySystemUnreachableHint(SYSTEM));
  assert.deepEqual(show("", null), { tone: "neutral", text: tn.proxyUnset });
  assert.deepEqual(proxyStatus("", null, tn), { tone: "neutral", text: tn.proxyUnset });
});
