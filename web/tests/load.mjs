// Loads TypeScript modules of web/src for the tests through vite, so they need no build and no extra dependency.
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { after } from "node:test";
import { createServer } from "vite";

const server = await createServer({
  root: join(dirname(fileURLToPath(import.meta.url)), ".."), configFile: false, logLevel: "error", appType: "custom",
  cacheDir: join(tmpdir(), "zeno-web-tests"), optimizeDeps: { noDiscovery: true }, server: { middlewareMode: true, hmr: false, ws: false, watch: null },
});
after(() => server.close());

/** `path` is relative to web/. */
export const load = (path) => server.ssrLoadModule(`/${path}`);
