import assert from "node:assert/strict";
import { test } from "node:test";
import {
  asCheckCode,
  bareHost,
  cleanHost,
  deriveRemoteFlow,
  isTailscaleHost,
  resolveApkReleaseUrl,
} from "../src/components/settings/remoteAccess.ts";

test("host normalization and Tailscale host detection", () => {
  assert.equal(cleanHost(" https://PC.Example.ts.net/ "), "PC.Example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net.:443"), "pc.example.ts.net");
  assert.equal(bareHost("PC.Example.ts.net:443"), "pc.example.ts.net");
  assert.equal(isTailscaleHost("pc.tailnet.ts.net"), true);
  assert.equal(isTailscaleHost("pc.tailnet.ts.net:443"), true);
  assert.equal(isTailscaleHost("remote.example.com"), false);
});

test("APK release URL prefers validated backend URL, falls back to desktop repo, and returns null offline", () => {
  assert.equal(
    resolveApkReleaseUrl("https://github.com/example-org/zeno/releases/latest", "other/repo"),
    "https://github.com/example-org/zeno/releases/latest",
  );
  assert.equal(
    resolveApkReleaseUrl("https://evil.example/app.apk", "example-org/zeno"),
    "https://github.com/example-org/zeno/releases/latest",
  );
  assert.equal(resolveApkReleaseUrl(null, "bad/../repo"), null);
  assert.equal(resolveApkReleaseUrl(null, null), null);
});

test("deriveRemoteFlow guides one-click setup and blocks QR pairing until precheck succeeds", () => {
  const runningUnserved = {
    ok: true,
    state: "running",
    host: "pc.tailnet.ts.net",
    serving: false,
    funnel: false,
    serve_command: "tailscale serve --bg 3723",
  };
  // Disabled + running Tailscale -> one-click setup_all, cannot check or pair yet.
  const s1 = deriveRemoteFlow({
    enabled: false,
    listening: false,
    address: "pc.tailnet.ts.net",
    dirty: false,
    showTailscale: true,
    tailscale: runningUnserved,
    renamedTo: null,
    check: null,
    checking: false,
  });
  assert.deepEqual(s1, {
    tailscaleReady: false,
    oneClickKind: "setup_all",
    canRunCheck: false,
    canPair: false,
    nextCheckAction: null,
  });

  // Enabled + listening, but serve not ready -> one-click enable_serve, still blocked.
  const s2 = deriveRemoteFlow({
    enabled: true,
    listening: true,
    address: "pc.tailnet.ts.net",
    dirty: false,
    showTailscale: true,
    tailscale: runningUnserved,
    renamedTo: null,
    check: null,
    checking: false,
  });
  assert.equal(s2.oneClickKind, "enable_serve");
  assert.equal(s2.canRunCheck, false);
  assert.equal(s2.canPair, false);

  // Serve ready + listening, precheck failed -> still blocks pairing and suggests next action.
  const runningServed = { ...runningUnserved, serving: true };
  const s3 = deriveRemoteFlow({
    enabled: true,
    listening: true,
    address: "pc.tailnet.ts.net",
    dirty: false,
    showTailscale: true,
    tailscale: runningServed,
    renamedTo: null,
    check: { ok: false, reachable: false, code: "serve_not_ready" },
    checking: false,
  });
  assert.equal(s3.canRunCheck, true);
  assert.equal(s3.canPair, false);
  assert.equal(s3.nextCheckAction, "enable_serve");

  // Precheck passed via tailscale_ip -> allows pairing.
  const s4 = deriveRemoteFlow({
    enabled: true,
    listening: true,
    address: "pc.tailnet.ts.net",
    dirty: false,
    showTailscale: true,
    tailscale: runningServed,
    renamedTo: null,
    check: { ok: true, reachable: true, via: "tailscale_ip" },
    checking: false,
  });
  assert.equal(s4.canPair, true);
  assert.equal(s4.nextCheckAction, null);

  assert.equal(asCheckCode("proxy_interference"), "proxy_interference");
  assert.equal(asCheckCode("unknown_code"), null);
});
