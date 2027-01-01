#!/usr/bin/env node
/**
 * Isolated runtime verification for Zeno console (`zeno-server --demo`).
 *
 * - Reuses an already built `backend/target/{release,debug}/zeno-server` binary (or `--bin` / `ZENO_SERVER_BIN`).
 * - Boots `zeno-server --demo --reset` on a random localhost port with an isolated temporary `TMPDIR` and `ZENO_ROOT`
 *   so real user data directories are never read or modified.
 * - Verifies homepage HTML and core read-only APIs (health, settings/info, config, domains, overview/todos,
 *   proposals, chat sessions/engines, schedules).
 * - Optionally runs a headless browser check via Playwright (`--browser` or `--browser=auto`) asserting zero
 *   `console.error`, zero `pageerror`, and zero 5xx responses while saving screenshots into a temporary directory.
 * - Reliably terminates the child server and cleans up temporary directories on exit or signal.
 */

import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { createRequire } from "node:module";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, "..");
const IS_WIN = process.platform === "win32";
const EXE = IS_WIN ? ".exe" : "";

function printHelp() {
  console.log(`Usage: node scripts/verify-runtime.mjs [options]

Options:
  --bin <path>            Explicit path to zeno-server binary (or set ZENO_SERVER_BIN)
  --web-dist <path>       Path to built console assets (default: web/dist)
  --locale <en|zh-CN>     Locale for --demo seed (default: en)
  --browser               Run Playwright headless browser zero-error check (fails if Playwright unavailable)
  --browser=auto          Run Playwright check when installed, skip gracefully otherwise
  --keep-screenshots      Copy browser screenshots to a separate temp dir that is kept after exit
  --timeout <ms>          Server readiness timeout in milliseconds (default: 15000)
  --json                  Emit final summary as JSON
  -h, --help              Show this help message
`);
}

function parseArgs(argv) {
  const opts = {
    bin: process.env.ZENO_SERVER_BIN || "",
    webDist: path.join(REPO_ROOT, "web", "dist"),
    locale: "en",
    browserMode: "off", // "off" | "required" | "auto"
    keepScreenshots: false,
    timeoutMs: 15000,
    json: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "-h" || arg === "--help") {
      printHelp();
      process.exit(0);
    } else if (arg === "--bin" && argv[i + 1]) {
      opts.bin = argv[++i];
    } else if (arg.startsWith("--bin=")) {
      opts.bin = arg.slice("--bin=".length);
    } else if (arg === "--web-dist" && argv[i + 1]) {
      opts.webDist = argv[++i];
    } else if (arg.startsWith("--web-dist=")) {
      opts.webDist = arg.slice("--web-dist=".length);
    } else if (arg === "--locale" && argv[i + 1]) {
      opts.locale = argv[++i];
    } else if (arg.startsWith("--locale=")) {
      opts.locale = arg.slice("--locale=".length);
    } else if (arg === "--browser") {
      opts.browserMode = "required";
    } else if (arg === "--browser=auto") {
      opts.browserMode = "auto";
    } else if (arg === "--browser=off") {
      opts.browserMode = "off";
    } else if (arg === "--keep-screenshots") {
      opts.keepScreenshots = true;
    } else if (arg === "--timeout" && argv[i + 1]) {
      opts.timeoutMs = Number(argv[++i]);
    } else if (arg.startsWith("--timeout=")) {
      opts.timeoutMs = Number(arg.slice("--timeout=".length));
    } else if (arg === "--json") {
      opts.json = true;
    } else {
      throw new Error(`Unknown option: ${arg} (run with --help for usage)`);
    }
  }
  if (!Number.isFinite(opts.timeoutMs) || opts.timeoutMs < 1000) {
    throw new Error(`Invalid --timeout value: ${opts.timeoutMs}`);
  }
  if (opts.locale !== "en" && opts.locale !== "zh-CN") {
    throw new Error(`Invalid --locale value: ${opts.locale} (expected en or zh-CN)`);
  }
  return opts;
}

function isExecutableFile(filePath) {
  try {
    const stat = fs.statSync(filePath);
    if (!stat.isFile()) return false;
    if (!IS_WIN) fs.accessSync(filePath, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

function resolveServerBinary(explicitBin) {
  const candidates = [];
  if (explicitBin) {
    candidates.push(path.resolve(explicitBin));
  } else {
    if (process.env.CARGO_TARGET_DIR) {
      const targetDir = path.resolve(process.env.CARGO_TARGET_DIR);
      candidates.push(
        path.join(targetDir, "release", `zeno-server${EXE}`),
        path.join(targetDir, "debug", `zeno-server${EXE}`),
      );
    }
    candidates.push(
      path.join(REPO_ROOT, "backend", "target", "release", `zeno-server${EXE}`),
      path.join(REPO_ROOT, "backend", "target", "debug", `zeno-server${EXE}`),
    );
  }
  for (const candidate of candidates) {
    if (isExecutableFile(candidate)) return candidate;
  }
  const searched = candidates.map((p) => `  - ${p}`).join("\n");
  throw new Error(
    [
      "Could not find a built `zeno-server` binary. Checked:",
      searched,
      "Build one first (release or debug):",
      "  cargo build --manifest-path backend/Cargo.toml --bin zeno-server",
      "  # or: cargo build --manifest-path backend/Cargo.toml --release --bin zeno-server",
      "Or pass an explicit path via `--bin <path>` / `ZENO_SERVER_BIN`.",
    ].join("\n"),
  );
}

function resolveWebDist(webDistArg) {
  const resolved = path.resolve(webDistArg);
  const indexHtml = path.join(resolved, "index.html");
  if (!fs.existsSync(indexHtml)) {
    throw new Error(
      [
        `Console assets not found at: ${indexHtml}`,
        "Build the web console first:",
        "  pnpm --dir web install --frozen-lockfile && pnpm --dir web build",
      ].join("\n"),
    );
  }
  return resolved;
}

function getFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      if (!addr || typeof addr === "string") {
        srv.close(() => reject(new Error("Failed to allocate random localhost port")));
        return;
      }
      const { port } = addr;
      srv.close((err) => (err ? reject(err) : resolve(port)));
    });
  });
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

async function fetchWithTimeout(url, timeoutMs = 5000) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetch(url, { signal: controller.signal, redirect: "manual" });
  } finally {
    clearTimeout(timer);
  }
}

async function fetchJson(baseUrl, routePath) {
  const res = await fetchWithTimeout(`${baseUrl}${routePath}`);
  const text = await res.text();
  let json;
  try {
    json = JSON.parse(text);
  } catch (err) {
    throw new Error(`${routePath} returned non-JSON (HTTP ${res.status}): ${text.slice(0, 200)}`);
  }
  return { status: res.status, headers: res.headers, json };
}

async function waitForServer(baseUrl, child, timeoutMs, getLogs) {
  const deadline = Date.now() + timeoutMs;
  let lastErr = "not ready yet";
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(`zeno-server exited prematurely with code ${child.exitCode}\n${getLogs()}`);
    }
    try {
      const res = await fetchWithTimeout(`${baseUrl}/api/health`, 1500);
      if (res.ok) {
        const body = await res.json();
        if (body && body.ok === true) return body;
      }
      lastErr = `HTTP ${res.status}`;
    } catch (err) {
      lastErr = err instanceof Error ? err.message : String(err);
    }
    await sleep(150);
  }
  throw new Error(`Timed out after ${timeoutMs}ms waiting for ${baseUrl}/api/health (${lastErr})\n${getLogs()}`);
}

async function loadPlaywright() {
  const names = ["playwright", "playwright-core"];
  for (const name of names) {
    try {
      const mod = await import(name);
      if (mod?.chromium) return { mod, source: name };
    } catch {
      // continue searching
    }
  }

  const searchBases = [
    REPO_ROOT,
    path.join(REPO_ROOT, "web"),
    path.join(REPO_ROOT, "desktop"),
  ];
  for (const cmd of ["npm", "pnpm"]) {
    const res = spawnSync(IS_WIN ? `${cmd}.cmd` : cmd, ["root", "-g"], { encoding: "utf8", timeout: 3000, shell: IS_WIN });
    if (res.status === 0 && res.stdout.trim()) {
      searchBases.push(res.stdout.trim());
    }
  }

  for (const base of searchBases) {
    if (!fs.existsSync(base)) continue;
    const anchor = path.join(base, "package.json");
    const req = createRequire(fs.existsSync(anchor) ? anchor : __filename);
    for (const name of names) {
      try {
        const resolved = req.resolve(name, { paths: [base, path.join(base, "node_modules")] });
        const mod = await import(pathToFileURL(resolved).href);
        if (mod?.chromium) return { mod, source: `${name} (${base})` };
      } catch {
        // continue searching
      }
    }
  }
  return null;
}

async function runBrowserCheck(baseUrl, screenshotDir) {
  const pw = await loadPlaywright();
  if (!pw) {
    return { available: false, screenshots: [], consoleErrors: [], pageErrors: [], serverErrors: [] };
  }

  fs.mkdirSync(screenshotDir, { recursive: true });
  const browser = await pw.mod.chromium.launch({ headless: true });
  const consoleErrors = [];
  const pageErrors = [];
  const serverErrors = [];
  const screenshots = [];

  try {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("pageerror", (err) => {
      pageErrors.push(err instanceof Error ? err.message : String(err));
    });
    page.on("response", (res) => {
      if (res.url().startsWith(baseUrl) && res.status() >= 500) {
        serverErrors.push(`${res.status()} ${res.url()}`);
      }
    });

    await page.goto(baseUrl, { waitUntil: "networkidle", timeout: 15000 });
    await page.waitForSelector("main", { state: "visible", timeout: 10000 });
    await page.waitForSelector(".zeno-splash", { state: "detached", timeout: 10000 }).catch(() => {});

    const homeShot = path.join(screenshotDir, "01-today.png");
    await page.screenshot({ path: homeShot, fullPage: false });
    screenshots.push({ name: "01-today.png", path: homeShot, bytes: fs.statSync(homeShot).size });

    const modKey = process.platform === "darwin" ? "Meta" : "Control";

    // Open Settings modal (`Cmd/Ctrl+,`)
    await page.keyboard.press(`${modKey}+Comma`);
    await page.waitForSelector("[role='dialog']", { state: "visible", timeout: 5000 });
    const settingsShot = path.join(screenshotDir, "02-settings.png");
    await page.screenshot({ path: settingsShot, fullPage: false });
    screenshots.push({ name: "02-settings.png", path: settingsShot, bytes: fs.statSync(settingsShot).size });
    await page.keyboard.press("Escape");
    await sleep(250);

    // Open Ask Zeno drawer (`Cmd/Ctrl+J`)
    await page.keyboard.press(`${modKey}+KeyJ`);
    await sleep(350);
    const askShot = path.join(screenshotDir, "03-ask-zeno.png");
    await page.screenshot({ path: askShot, fullPage: false });
    screenshots.push({ name: "03-ask-zeno.png", path: askShot, bytes: fs.statSync(askShot).size });

    for (const s of screenshots) {
      assert(s.bytes > 0, `Screenshot is empty: ${s.path}`);
    }
    assert(consoleErrors.length === 0, `Browser console.error (${consoleErrors.length}): ${consoleErrors.join(" | ")}`);
    assert(pageErrors.length === 0, `Browser pageerror (${pageErrors.length}): ${pageErrors.join(" | ")}`);
    assert(serverErrors.length === 0, `Browser 5xx responses (${serverErrors.length}): ${serverErrors.join(" | ")}`);

    return { available: true, source: pw.source, screenshots, consoleErrors, pageErrors, serverErrors };
  } finally {
    await browser.close();
  }
}

function killProcessTreeSync(child) {
  if (!child || child.exitCode !== null) return;
  if (IS_WIN && child.pid) {
    spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
    return;
  }
  try {
    child.kill("SIGKILL");
  } catch {
    // ignore
  }
}

async function stopChildProcess(child) {
  if (!child || child.exitCode !== null) return;
  await new Promise((resolve) => {
    let settled = false;
    const done = () => {
      if (!settled) {
        settled = true;
        clearTimeout(killTimer);
        resolve();
      }
    };
    child.once("exit", done);
    if (IS_WIN && child.pid) {
      spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
      const killTimer = setTimeout(done, 1500);
      return;
    }
    const killTimer = setTimeout(() => {
      if (child.exitCode === null) {
        try {
          child.kill("SIGKILL");
        } catch {
          // ignore
        }
      }
      setTimeout(done, 300);
    }, 3000);
    try {
      child.kill("SIGTERM");
    } catch {
      done();
    }
  });
}

async function main() {
  let opts = { json: false };
  try {
    opts = parseArgs(process.argv.slice(2));
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    console.error(`FAIL: ${message}`);
    process.exit(2);
  }
  let serverBin;
  let webDist;
  try {
    serverBin = resolveServerBinary(opts.bin);
    webDist = resolveWebDist(opts.webDist);
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    if (opts.json) console.error(JSON.stringify({ ok: false, error: message, checks: [] }, null, 2));
    else console.error(`FAIL: ${message}`);
    process.exit(1);
  }
  const port = await getFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;

  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-verify-runtime-"));
  const demoTmp = path.join(tmpRoot, "tmp");
  const unusedRoot = path.join(tmpRoot, "unused-root");
  const screenshotDir = path.join(tmpRoot, "screenshots");
  fs.mkdirSync(demoTmp, { recursive: true, mode: 0o700 });
  const realDemoTmp = fs.realpathSync(demoTmp);

  let child = null;
  let cleaned = false;
  let keptScreenshotDir = null;
  const logLines = [];

  const cleanupSync = () => {
    if (cleaned) return;
    cleaned = true;
    killProcessTreeSync(child);
    try {
      fs.rmSync(tmpRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
    } catch {
      // ignore
    }
  };

  const cleanupAsync = async () => {
    if (cleaned) return;
    cleaned = true;
    await stopChildProcess(child);
    try {
      fs.rmSync(tmpRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 150 });
    } catch {
      // ignore
    }
  };

  const onSignal = (sig) => {
    cleanupSync();
    process.exit(sig === "SIGINT" ? 130 : 143);
  };
  process.once("SIGINT", onSignal);
  process.once("SIGTERM", onSignal);
  process.once("SIGHUP", onSignal);

  const results = [];
  const record = (name, detail) => {
    results.push({ name, status: "PASS", detail });
    if (!opts.json) console.log(`PASS  ${name}${detail ? ` — ${detail}` : ""}`);
  };
  const recordSkip = (name, detail) => {
    results.push({ name, status: "SKIP", detail });
    if (!opts.json) console.log(`SKIP  ${name}${detail ? ` — ${detail}` : ""}`);
  };

  try {
    const serverArgs = [
      "--host", "127.0.0.1",
      "--port", String(port),
      "--demo",
      "--reset",
      "--locale", opts.locale,
      "--web-dist", webDist,
    ];
    child = spawn(serverBin, serverArgs, {
      cwd: REPO_ROOT,
      env: {
        ...process.env,
        TMPDIR: demoTmp,
        TEMP: demoTmp,
        TMP: demoTmp,
        ZENO_ROOT: unusedRoot,
      },
      stdio: ["ignore", "pipe", "pipe"],
    });
    const pushLog = (stream, chunk) => {
      for (const line of chunk.toString("utf8").split(/\r?\n/)) {
        if (line.trim()) {
          logLines.push(`[${stream}] ${line}`);
          if (logLines.length > 80) logLines.shift();
        }
      }
    };
    child.stdout.on("data", (c) => pushLog("stdout", c));
    child.stderr.on("data", (c) => pushLog("stderr", c));

    const getLogs = () => (logLines.length ? `Server logs:\n${logLines.join("\n")}` : "(no server output)");

    // 1. Wait for readiness + health
    const health = await waitForServer(baseUrl, child, opts.timeoutMs, getLogs);
    assert(typeof health.time === "string" && health.time.length > 0, "GET /api/health missing time");
    record("GET /api/health", `ok=true (${baseUrl})`);

    // 2. Verify strict temp-dir isolation via /api/settings/info
    const infoRes = await fetchJson(baseUrl, "/api/settings/info");
    assert(infoRes.status === 200 && infoRes.json.ok === true, `GET /api/settings/info failed: HTTP ${infoRes.status}`);
    assert(infoRes.json.demo === true, "Expected demo=true in /api/settings/info");
    const reportedRoot = typeof infoRes.json.data_root === "string" ? infoRes.json.data_root : "";
    const normalizedRoot = reportedRoot ? fs.realpathSync(reportedRoot) : "";
    const cmp = (p) => (IS_WIN ? p.toLowerCase() : p);
    assert(
      cmp(normalizedRoot).startsWith(cmp(realDemoTmp + path.sep)),
      `Isolation violation: data_root (${reportedRoot}) is outside isolated temp dir (${realDemoTmp})`,
    );
    assert(infoRes.json.domains_count >= 3, `Expected >= 3 demo domains, got ${infoRes.json.domains_count}`);
    assert(infoRes.json.todos_open > 0, `Expected open demo todos, got ${infoRes.json.todos_open}`);
    record("Isolation & /api/settings/info", `demo=true, root isolated in temp dir, domains=${infoRes.json.domains_count}, open_todos=${infoRes.json.todos_open}`);

    // 3. Homepage HTML & favicon
    const homeRes = await fetchWithTimeout(`${baseUrl}/`);
    const homeHtml = await homeRes.text();
    const homeCt = homeRes.headers.get("content-type") || "";
    assert(homeRes.status === 200, `GET / returned HTTP ${homeRes.status}`);
    assert(homeCt.toLowerCase().includes("text/html"), `GET / unexpected content-type: ${homeCt}`);
    assert(homeHtml.includes('id="root"'), 'GET / HTML missing <div id="root">');
    assert(homeHtml.includes("<script"), "GET / HTML missing script bundle tag");
    const favRes = await fetchWithTimeout(`${baseUrl}/favicon.svg`);
    assert(favRes.status === 200, `GET /favicon.svg returned HTTP ${favRes.status}`);
    record("GET / & /favicon.svg", `HTTP 200 (${homeHtml.length} bytes HTML)`);

    // 4. Config endpoint
    const cfgRes = await fetchJson(baseUrl, "/api/config");
    assert(cfgRes.status === 200 && cfgRes.json.demo === true && cfgRes.json.first_run === false, "GET /api/config invalid demo/first_run flags");
    assert(Array.isArray(cfgRes.json.domains) && cfgRes.json.domains.length >= 3, "GET /api/config missing demo domains");
    assert(cfgRes.json.collector_schema && typeof cfgRes.json.collector_schema === "object", "GET /api/config missing collector_schema");
    record("GET /api/config", `demo=true, first_run=false, domains=${cfgRes.json.domains.length}`);

    // 5. Domains endpoint
    const domRes = await fetchJson(baseUrl, "/api/domains");
    assert(domRes.status === 200 && domRes.json.ok === true, `GET /api/domains failed: HTTP ${domRes.status}`);
    const domIds = Array.isArray(domRes.json.domains) ? domRes.json.domains.map((d) => d.id) : [];
    for (const expected of ["work", "side", "personal"]) {
      assert(domIds.includes(expected), `GET /api/domains missing expected demo domain: ${expected}`);
    }
    record("GET /api/domains", `domains=[${domIds.join(", ")}]`);

    // 6. Overview & todos across demo domains
    const ovRes = await fetchJson(baseUrl, "/api/overview");
    assert(ovRes.status === 200, `GET /api/overview failed: HTTP ${ovRes.status}`);
    assert(ovRes.json.todos && typeof ovRes.json.todos === "object", "GET /api/overview missing todos map");
    let totalTodos = 0;
    for (const expected of ["work", "side", "personal"]) {
      const list = ovRes.json.todos[expected];
      assert(Array.isArray(list) && list.length > 0, `GET /api/overview todos.${expected} is empty`);
      totalTodos += list.length;
    }
    assert(ovRes.json.todo_versions && typeof ovRes.json.todo_versions === "object", "GET /api/overview missing todo_versions");
    const ovStatus = await fetchJson(baseUrl, "/api/overview/status");
    assert(ovStatus.status === 200 && ovStatus.json.demo === true, `GET /api/overview/status failed: HTTP ${ovStatus.status}`);
    assert(Array.isArray(ovStatus.json.daemons), "GET /api/overview/status missing daemons array");
    record("GET /api/overview", `total_todos=${totalTodos}, daemons=${ovStatus.json.daemons.length}`);

    // 7. Additional core read-only endpoints (proposals, chat, schedules)
    const propRes = await fetchJson(baseUrl, "/api/proposals");
    assert(propRes.status === 200 && propRes.json.ok === true && Array.isArray(propRes.json.proposals), "GET /api/proposals invalid payload");
    const sessRes = await fetchJson(baseUrl, "/api/chat/sessions");
    assert(sessRes.status === 200 && sessRes.json.ok === true, "GET /api/chat/sessions failed");
    const engRes = await fetchJson(baseUrl, "/api/chat/engines");
    assert(engRes.status === 200 && engRes.json.ok === true && Array.isArray(engRes.json.catalog?.all_providers), "GET /api/chat/engines failed");
    const schedRes = await fetchJson(baseUrl, "/api/schedules");
    assert(schedRes.status === 200 && schedRes.json.ok === true && typeof schedRes.json.schedules === "object", "GET /api/schedules failed");
    const logSrcRes = await fetchJson(baseUrl, "/api/logs/sources");
    assert(logSrcRes.status === 200 && logSrcRes.json.ok === true && Array.isArray(logSrcRes.json.sources), "GET /api/logs/sources failed");
    const logReadRes = await fetchJson(baseUrl, "/api/logs/read?source=events");
    assert(logReadRes.status === 200 && logReadRes.json.ok === true && Array.isArray(logReadRes.json.entries), "GET /api/logs/read failed");
    const logBundleRes = await fetchJson(baseUrl, "/api/logs/bundle");
    assert(logBundleRes.status === 200 && logBundleRes.json.ok === true && typeof logBundleRes.json.markdown === "string", "GET /api/logs/bundle failed");
    record("GET /api/proposals, /api/chat/*, /api/schedules, /api/logs/*", `proposals=${propRes.json.proposals.length}, engines=${engRes.json.catalog.all_providers.length}, log_sources=${logSrcRes.json.sources.length}`);

    // 8. Optional headless browser verification
    if (opts.browserMode !== "off") {
      const browserRes = await runBrowserCheck(baseUrl, screenshotDir);
      if (!browserRes.available) {
        if (opts.browserMode === "required") {
          throw new Error(
            "Playwright is not installed in this environment. Install `playwright` (or `playwright-core`) or run with `--browser=auto` / omit `--browser`.",
          );
        }
        recordSkip("Playwright browser check", "Playwright not found in local/global node_modules");
      } else {
        if (opts.keepScreenshots) {
          keptScreenshotDir = fs.mkdtempSync(path.join(os.tmpdir(), "zeno-verify-screenshots-"));
          for (const shot of browserRes.screenshots) {
            const dest = path.join(keptScreenshotDir, shot.name);
            fs.copyFileSync(shot.path, dest);
            shot.path = dest;
          }
        }
        record(
          "Playwright browser check",
          `0 console.error, 0 pageerror, 0 5xx; screenshots=${browserRes.screenshots.length}${keptScreenshotDir ? ` (kept in ${keptScreenshotDir})` : " (temp, auto-cleaned)"}`,
        );
      }
    }

    await cleanupAsync();
    assert(!fs.existsSync(tmpRoot), `Temporary directory was not removed: ${tmpRoot}`);

    const passedCount = results.filter((r) => r.status === "PASS").length;
    const skippedCount = results.filter((r) => r.status === "SKIP").length;
    if (opts.json) {
      console.log(
        JSON.stringify(
          {
            ok: true,
            binary: serverBin,
            webDist,
            port,
            passed: passedCount,
            skipped: skippedCount,
            checks: results,
            keptScreenshotDir,
          },
          null,
          2,
        ),
      );
    } else {
      const counts = skippedCount > 0 ? `${passedCount} passed, ${skippedCount} skipped` : `${passedCount} passed`;
      console.log(`\nRESULT: PASS (${counts}, binary=${path.relative(REPO_ROOT, serverBin) || serverBin}, temp dir cleaned)`);
    }
  } catch (err) {
    await cleanupAsync();
    const message = err instanceof Error ? err.message : String(err);
    if (opts.json) {
      console.error(JSON.stringify({ ok: false, error: message, checks: results }, null, 2));
    } else {
      console.error(`\nFAIL: ${message}`);
    }
    process.exit(1);
  }
}

main();
