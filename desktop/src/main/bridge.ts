import crypto from "node:crypto";
import http from "node:http";
import type { DaemonStatusItem } from "./supervisor";

export interface SupervisorBridgeDeps {
  getDaemonStatuses: () => DaemonStatusItem[];
  restartDaemon: (name: string) => Promise<{ ok: boolean; label?: string; error?: string }>;
  onNotify: (payload: { title: string; subtitle: string; body: string }) => void;
}
export interface SupervisorBridge { url: string; port: number; token: string; close: () => Promise<void> }

function sendJson(res: http.ServerResponse, status: number, body: unknown): void {
  const payload = Buffer.from(JSON.stringify(body), "utf-8");
  res.writeHead(status, { "Content-Type": "application/json; charset=utf-8", "Content-Length": String(payload.length), "Cache-Control": "no-store" });
  res.end(payload);
}

function readJsonBody(req: http.IncomingMessage): Promise<Record<string, unknown>> {
  return new Promise((resolve) => {
    const chunks: Buffer[] = [];
    let total = 0;
    req.on("data", (chunk: Buffer) => { if ((total += chunk.length) <= 1_000_000) chunks.push(chunk); });
    req.on("end", () => {
      try {
        const parsed = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf-8")) : null;
        resolve(parsed && typeof parsed === "object" ? (parsed as Record<string, unknown>) : {});
      } catch { resolve({}); }
    });
    req.on("error", () => resolve({}));
  });
}

function isAuthorized(authHeader: string | undefined, expectedToken: string): boolean {
  if (!authHeader?.startsWith("Bearer ")) return false;
  const given = Buffer.from(authHeader.slice(7), "utf-8");
  const expected = Buffer.from(expectedToken, "utf-8");
  return given.length === expected.length && crypto.timingSafeEqual(given, expected);
}

export async function startBridge(deps: SupervisorBridgeDeps): Promise<SupervisorBridge> {
  const token = crypto.randomBytes(32).toString("hex");
  const server = http.createServer(async (req, res) => {
    if (!isAuthorized(req.headers.authorization, token)) return sendJson(res, 401, { ok: false, error: "unauthorized" });
    const urlPath = (req.url || "/").split("?", 1)[0];
    if (req.method === "GET" && urlPath === "/daemons") return sendJson(res, 200, deps.getDaemonStatuses());
    if (req.method === "POST" && urlPath === "/daemons/restart") {
      const body = await readJsonBody(req);
      const name = typeof body.name === "string" ? body.name.trim() : "";
      if (name !== "feishu-events" && name !== "wecom-events") return sendJson(res, 400, { ok: false, error: "只能重启：feishu-events / wecom-events" });
      const result = await deps.restartDaemon(name);
      return sendJson(res, result.ok ? 200 : 500, result);
    }
    if (req.method === "POST" && urlPath === "/notify") {
      const body = await readJsonBody(req);
      deps.onNotify({
        title: typeof body.title === "string" && body.title.trim() ? body.title.trim() : "Zeno",
        subtitle: typeof body.subtitle === "string" ? body.subtitle.trim() : "",
        body: typeof body.body === "string" ? body.body : "",
      });
      return sendJson(res, 200, { ok: true });
    }
    sendJson(res, 404, { ok: false, error: "not found" });
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => { server.removeListener("error", reject); resolve(); });
  });
  const addr = server.address();
  const port = typeof addr === "object" && addr ? addr.port : 0;
  return { url: `http://127.0.0.1:${port}`, port, token, close: () => new Promise<void>((r) => server.close(() => r())) };
}
