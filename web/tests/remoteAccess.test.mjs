import assert from "node:assert/strict";
import { test } from "node:test";
import {
  bareHost,
  cleanHost,
  deriveRemoteFlow,
  isTailscaleHost,
} from "../src/components/settings/remoteAccess.ts";

test("host normalization and Tailscale host detection", () => {
  assert.equal(cleanHost(" https://PC.Example.ts.net/ "), "PC.Example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net.:443"), "pc.example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net:443"), "pc.example.ts.net");
  assert.equal(isTailscaleHost("pc.tailnet.ts.net"), true);
  assert.equal(isTailscaleHost("pc.tailnet.ts.net:443"), true);
  assert.equal(isTailscaleHost("remote.example.com"), false);
});

test("the address is set up first, then checked, and only then can a phone be paired", () => {
  const tailscale = { ok: true, state: "running", host: "pc.tailnet.ts.net", serving: false, funnel: false, serve_command: "" };
  const base = { enabled: true, listening: true, address: "pc.tailnet.ts.net", dirty: false, showTailscale: true, tailscale, renamedTo: null, check: null };
  const flow = (over) => deriveRemoteFlow({ ...base, ...over });
  const served = { ...tailscale, serving: true };

  assert.deepEqual(flow({ enabled: false, listening: false }), { tailscaleReady: false, oneClickKind: "setup_all", canRunCheck: false, canPair: false });
  assert.deepEqual(flow({}), { tailscaleReady: false, oneClickKind: "enable_serve", canRunCheck: false, canPair: false });
  assert.deepEqual(flow({ tailscale: served }), { tailscaleReady: true, oneClickKind: null, canRunCheck: true, canPair: false });
  assert.equal(flow({ tailscale: served, check: { ok: false, error: "x" } }).canPair, false);
  assert.equal(flow({ tailscale: served, check: { ok: true } }).canPair, true);
  // A good answer does not outlive the state it was given for.
  for (const over of [{ listening: false }, { dirty: true }, { renamedTo: "new.tailnet.ts.net" }, { tailscale }]) {
    assert.equal(flow({ tailscale: served, check: { ok: true }, ...over }).canPair, false, JSON.stringify(over));
  }
  // An address of another private network needs no Tailscale.
  assert.equal(flow({ address: "remote.example.com", showTailscale: false, tailscale: null, check: { ok: true } }).canPair, true);
});
