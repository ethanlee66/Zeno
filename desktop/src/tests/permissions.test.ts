import assert from "node:assert/strict";
import test from "node:test";
import {
  installConsolePermissionHandlers,
  isAllowedConsoleOrigin,
  isAudioOnlyMediaRequest,
  shouldAllowConsolePermission,
  type MacMediaStatus,
} from "../main/permissions";

test("console permission policy allows local microphone and denies video or foreign origins", async (t) => {
  await t.test("origin allowlist matches local console port and optional devUrl only", () => {
    assert.equal(isAllowedConsoleOrigin("http://127.0.0.1:3721/", 3721), true);
    assert.equal(isAllowedConsoleOrigin("http://localhost:3721/ask", 3721), true);
    assert.equal(isAllowedConsoleOrigin("http://127.0.0.1:5173/", 3721, "http://127.0.0.1:5173"), true);
    assert.equal(isAllowedConsoleOrigin("http://127.0.0.1:9999/", 3721), false);
    assert.equal(isAllowedConsoleOrigin("https://evil.example/", 3721), false);
    assert.equal(isAllowedConsoleOrigin("data:text/html,hello", 3721), false);
    assert.equal(isAllowedConsoleOrigin("about:blank", 3721), false);
    assert.equal(isAllowedConsoleOrigin("file:///tmp/index.html", 3721), false);
  });

  await t.test("media permission allows audio-only microphone and blocks camera/video", () => {
    assert.equal(isAudioOnlyMediaRequest(["audio"]), true);
    assert.equal(isAudioOnlyMediaRequest(undefined, "audio"), true);
    assert.equal(isAudioOnlyMediaRequest(["video"]), false);
    assert.equal(isAudioOnlyMediaRequest(["audio", "video"]), false);
    assert.equal(isAudioOnlyMediaRequest(undefined, "video"), false);

    assert.equal(
      shouldAllowConsolePermission({
        permission: "media",
        requestingUrl: "http://127.0.0.1:3721",
        port: 3721,
        mediaTypes: ["audio"],
      }),
      true,
    );
    assert.equal(
      shouldAllowConsolePermission({
        permission: "media",
        requestingUrl: "http://127.0.0.1:3721",
        port: 3721,
        mediaTypes: ["video"],
      }),
      false,
    );
    assert.equal(
      shouldAllowConsolePermission({
        permission: "media",
        requestingUrl: "https://evil.example",
        port: 3721,
        mediaTypes: ["audio"],
      }),
      false,
    );
    assert.equal(
      shouldAllowConsolePermission({
        permission: "geolocation",
        requestingUrl: "http://127.0.0.1:3721",
        port: 3721,
      }),
      false,
    );
  });

  await t.test("macOS TCC status is consulted and prompted when not-determined", async () => {
    let checkHandler: ((...args: any[]) => boolean) | null = null;
    let reqHandler: ((...args: any[]) => void) | null = null;
    let status: MacMediaStatus = "not-determined";
    let asked = 0;

    installConsolePermissionHandlers(
      {
        setPermissionCheckHandler(fn: any) { checkHandler = fn; },
        setPermissionRequestHandler(fn: any) { reqHandler = fn; },
      } as any,
      {
        getPort: () => 3721,
        platform: "darwin",
        getMicrophoneStatus: () => status,
        askMicrophoneAccess: async () => { asked += 1; return true; },
      },
    );

    const fakeWc = { getURL: () => "http://127.0.0.1:3721/" };
    assert.equal(checkHandler!(fakeWc, "media", "http://127.0.0.1:3721", { mediaType: "audio" }), true);
    assert.equal(checkHandler!(fakeWc, "media", "http://127.0.0.1:3721", { mediaType: "video" }), false);

    const granted = await new Promise<boolean>((resolve) => {
      reqHandler!(fakeWc, "media", resolve, { requestingUrl: "http://127.0.0.1:3721/", mediaTypes: ["audio"] });
    });
    assert.equal(granted, true);
    assert.equal(asked, 1);

    status = "denied";
    assert.equal(checkHandler!(fakeWc, "media", "http://127.0.0.1:3721", { mediaType: "audio" }), false);
    const denied = await new Promise<boolean>((resolve) => {
      reqHandler!(fakeWc, "media", resolve, { requestingUrl: "http://127.0.0.1:3721/", mediaTypes: ["audio"] });
    });
    assert.equal(denied, false);
    assert.equal(asked, 1);
  });
});
