import assert from "node:assert/strict";
import { test } from "node:test";
import {
  bareHost,
  cleanHost,
  deriveRemoteFlow,
  isLanReady,
  isListening,
  isTailscaleHost,
  PROXY_EXAMPLES,
} from "../src/components/settings/remoteAccess.ts";

test("host normalization and Tailscale host detection", () => {
  assert.equal(cleanHost(" https://PC.Example.ts.net/ "), "PC.Example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net.:443"), "pc.example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net:443"), "pc.example.ts.net");
  assert.equal(isTailscaleHost("pc.tailnet.ts.net"), true);
  assert.equal(isTailscaleHost("pc.tailnet.ts.net:443"), true);
  assert.equal(isTailscaleHost("remote.example.com"), false);
});

test("the address is set up first, then checked", () => {
  const tailscale = { ok: true, state: "running", host: "pc.tailnet.ts.net", serving: false, funnel: false, serve_command: "" };
  const base = { enabled: true, listening: true, address: "pc.tailnet.ts.net", dirty: false, showTailscale: true, tailscale, renamedTo: null };
  const flow = (over) => deriveRemoteFlow({ ...base, ...over });
  const served = { ...tailscale, serving: true };

  assert.deepEqual(flow({ enabled: false, listening: false }), { tailscaleReady: false, oneClickKind: "setup_all", canRunCheck: false });
  assert.deepEqual(flow({}), { tailscaleReady: false, oneClickKind: "enable_serve", canRunCheck: false });
  assert.deepEqual(flow({ tailscale: served }), { tailscaleReady: true, oneClickKind: null, canRunCheck: true });
  // An answer does not outlive the state it was given for.
  for (const over of [{ listening: false }, { dirty: true }, { renamedTo: "new.tailnet.ts.net" }, { tailscale }]) {
    assert.equal(flow({ tailscale: served, ...over }).canRunCheck, false, JSON.stringify(over));
  }
  // An address of another private network needs no Tailscale.
  assert.equal(flow({ address: "remote.example.com", showTailscale: false, tailscale: null }).canRunCheck, true);
});

test("the LAN is ready once the saved port listens and there is an address", () => {
  const config = { enabled: true, port: 3724, host: "" };
  const status = { listening: true, port: 3724, address: "192.168.1.23", candidates: [], fingerprint: "ABCD:EF01:2345:6789" };
  assert.equal(isLanReady(config, status), true);
  assert.equal(isLanReady({ ...config, enabled: false }, status), false);
  for (const over of [{ listening: false }, { port: 3725 }, { address: null }]) assert.equal(isLanReady(config, { ...status, ...over }), false, JSON.stringify(over));
});

test("the public listener runs only with the saved port, and the proxy examples lead to it", () => {
  const tunnel = { enabled: true, provider: "self_hosted_proxy", port: 3725, host: "zeno.example.com" };
  assert.equal(isListening(tunnel, { listening: true, port: 3725 }), true);
  for (const [config, port] of [[{ ...tunnel, enabled: false }, 3725], [tunnel, 3726]]) assert.equal(isListening(config, { listening: true, port }), false);
  for (const example of Object.values(PROXY_EXAMPLES)) {
    const text = example(tunnel);
    for (const part of ["zeno.example.com", "127.0.0.1:3725", "X-Real-IP"]) assert.ok(text.includes(part), part);
  }
});
