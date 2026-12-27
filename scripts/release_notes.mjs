#!/usr/bin/env node
// Extract a version section from CHANGELOG.md and render GitHub Release notes.
// Usage: node scripts/release_notes.mjs --version 0.1.9 [--tag v0.1.9] [--changelog CHANGELOG.md] [--android-apk Zeno-0.1.9-android-arm64.apk]
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/**
 * Extract the Markdown body under `## [<version>]` (or `## [v<version>]`) up to the next `## [` heading.
 * Falls back to `## [Unreleased]` only when the exact version heading is absent and Unreleased has bullet entries.
 */
export function extractChangelogSection(changelogText, rawVersion) {
  const cleanVersion = String(rawVersion ?? "").trim().replace(/^v/i, "");
  if (!cleanVersion) return "";
  const lines = String(changelogText ?? "").replace(/\r\n/g, "\n").split("\n");
  const escaped = cleanVersion.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const exactHeadingRe = new RegExp(`^##\\s+\\[v?${escaped}\\](?:\\s|$|-)`, "i");
  const anyVersionHeadingRe = /^##\s+\[[^\]]+\]/;
  const unreleasedHeadingRe = /^##\s+\[Unreleased\]/i;

  const collectFrom = (predicate) => {
    let startIdx = -1;
    for (let i = 0; i < lines.length; i++) {
      if (predicate(lines[i])) {
        startIdx = i + 1;
        break;
      }
    }
    if (startIdx < 0) return "";
    const out = [];
    for (let i = startIdx; i < lines.length; i++) {
      if (anyVersionHeadingRe.test(lines[i])) break;
      out.push(lines[i]);
    }
    return out.join("\n").trim();
  };

  const exact = collectFrom((line) => exactHeadingRe.test(line));
  if (exact) return exact;

  const unreleased = collectFrom((line) => unreleasedHeadingRe.test(line));
  return /^[-*]\s+/m.test(unreleased) ? unreleased : "";
}

export function buildReleaseNotes({ version, tag, changelogText, androidApk = "" }) {
  const cleanVersion = String(version || tag || "").trim().replace(/^v/i, "");
  const displayTag = tag ? String(tag).trim() : `v${cleanVersion}`;
  const cleanAndroidApk = String(androidApk ?? "").trim();
  const section = extractChangelogSection(changelogText, cleanVersion);

  const downloadRows = [
    "| Platform | App / Installer | CLI + Web Console |",
    "|---|---|---|",
    "| **macOS Apple Silicon (`arm64`)** | `Zeno-*-mac-arm64.dmg` (`.zip` for auto-update) | `zeno-*-darwin-arm64.tar.gz` |",
    "| **macOS Intel (`x64`)** | `Zeno-*-mac-x64.dmg` (`.zip` for auto-update) | `zeno-*-darwin-x64.tar.gz` |",
    "| **Linux (`x64`)** | `Zeno-*-linux-x86_64.AppImage` / `*-amd64.deb` *(experimental)* | `zeno-*-linux-x64.tar.gz` |",
    "| **Windows (`x64`)** | `Zeno-*-win-x64.exe` *(unsigned NSIS installer)* | `zeno-*-win32-x64.zip` |",
  ];
  if (cleanAndroidApk) {
    downloadRows.push(`| **Android 13+ (\`arm64-v8a\`)** | \`${cleanAndroidApk}\` *(companion app)* | — |`);
  }

  const androidSection = cleanAndroidApk
    ? [
        "",
        "### Android Companion APK / 安卓伴侣客户端说明",
        "",
        `Requires **Android 13+ (\`arm64-v8a\`)**. \`${cleanAndroidApk}\` is signed with Zeno's independent open-source release key so future GitHub Releases can upgrade in-place (if you previously installed a locally self-signed APK from \`mobile/scripts/build-apk.sh\`, uninstall it first or keep building locally). Install the APK, turn on one of the connections in **Settings → Remote access** (same Wi-Fi, Tailscale or a public domain), and scan the pairing QR code.`,
        "",
        `需要 **Android 13+（\`arm64-v8a\`）**。\`${cleanAndroidApk}\` 使用 Zeno 独立开源发布密钥签名，后续从 GitHub Releases 下载可直接覆盖升级（若此前安装过 \`mobile/scripts/build-apk.sh\` 本地自签包，需先卸载再安装，或继续用本机密钥自编译）。安装 APK 后，在控制台**设置 → 远程访问**里开启一种连接方式（同一 Wi-Fi、Tailscale 或公网域名），再扫描配对二维码即可使用。`,
      ]
    : [];

  const downloadsBlock = [
    "### Downloads / 下载说明",
    "",
    ...downloadRows,
    "",
    "### macOS First Launch (Unsigned Build) / macOS 首次打开说明",
    "",
    "This build is **ad-hoc signed without an Apple Developer ID certificate or notarization**. After dragging `Zeno.app` to `/Applications`, clear the quarantine attribute once before opening (subsequent in-app updates handle this automatically):",
    "",
    "本版本使用 **ad-hoc 自签名（无 Apple 开发者签名与公证）**。首次安装将 `Zeno.app` 拖入「应用程序」后，打开前请先在终端执行一次（后续通过应用内自动更新升级无需再次执行）：",
    "",
    "```bash",
    "xattr -cr /Applications/Zeno.app",
    "```",
    "",
    "### Windows First Launch (Unsigned Installer) / Windows 首次安装说明",
    "",
    "The Windows NSIS installer is currently **unsigned**. If Microsoft Defender SmartScreen shows a warning on first run, click **More info → Run anyway** (「更多信息 → 仍要运行」).",
    ...androidSection,
    "",
    "### CLI + Web Tarball Quick Start / 命令行包快速启动",
    "",
    "```bash",
    "tar -xzf zeno-*.tar.gz && cd zeno-*",
    "./bin/zeno-server --demo    # http://127.0.0.1:3721",
    "",
    "# Windows (PowerShell, after extracting zeno-*-win32-x64.zip)",
    ".\\bin\\zeno-server.exe --demo",
    "```",
  ].join("\n");

  const parts = [`## Zeno ${displayTag}`];
  if (section) {
    parts.push("", section, "", "---");
  }
  parts.push("", downloadsBlock, "");
  return parts.join("\n");
}

function parseArgs(argv) {
  const opts = { version: "", tag: "", changelog: path.join(CODE_DIR, "CHANGELOG.md"), androidApk: "" };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--version" && argv[i + 1]) opts.version = argv[++i];
    else if (a.startsWith("--version=")) opts.version = a.slice("--version=".length);
    else if (a === "--tag" && argv[i + 1]) opts.tag = argv[++i];
    else if (a.startsWith("--tag=")) opts.tag = a.slice("--tag=".length);
    else if (a === "--changelog" && argv[i + 1]) opts.changelog = path.resolve(argv[++i]);
    else if (a.startsWith("--changelog=")) opts.changelog = path.resolve(a.slice("--changelog=".length));
    else if (a === "--android-apk" && argv[i + 1]) opts.androidApk = argv[++i];
    else if (a.startsWith("--android-apk=")) opts.androidApk = a.slice("--android-apk=".length);
  }
  return opts;
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const opts = parseArgs(process.argv.slice(2));
  if (!opts.version && !opts.tag) {
    const pkg = JSON.parse(fs.readFileSync(path.join(CODE_DIR, "desktop", "package.json"), "utf-8"));
    opts.version = pkg.version;
  }
  const changelogText = fs.existsSync(opts.changelog) ? fs.readFileSync(opts.changelog, "utf-8") : "";
  process.stdout.write(
    buildReleaseNotes({
      version: opts.version,
      tag: opts.tag,
      changelogText,
      androidApk: opts.androidApk,
    }),
  );
}
