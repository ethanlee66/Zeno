import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { buildReleaseNotes, extractChangelogSection } from "../../scripts/release_notes.mjs";

const CODE_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");

describe("release_notes", () => {
  it("extracts an exact version section from CHANGELOG.md", () => {
    const sample = [
      "# Changelog",
      "",
      "## [Unreleased]",
      "",
      "## [0.1.9] - 2026-12-20",
      "",
      "### Added",
      "- Built-in updater",
      "",
      "## [0.1.8] - 2026-12-20",
      "",
      "### Changed",
      "- Unified trace",
    ].join("\n");
    assert.equal(extractChangelogSection(sample, "0.1.9"), "### Added\n- Built-in updater");
    assert.equal(extractChangelogSection(sample, "v0.1.8"), "### Changed\n- Unified trace");
    assert.equal(extractChangelogSection(sample, "9.9.9"), "");
  });

  it("renders v0.1.9 release notes from the real CHANGELOG.md", () => {
    const changelogText = fs.readFileSync(path.join(CODE_DIR, "CHANGELOG.md"), "utf-8");
    const notes = buildReleaseNotes({ version: "0.1.9", tag: "v0.1.9", changelogText });
    assert.match(notes, /^## Zeno v0\.1\.9\n/);
    assert.match(notes, /Built-in cross-platform desktop self-updater/);
    assert.match(notes, /On-demand inline reply drafting in Todo workbench/);
    assert.match(notes, /### Downloads \/ 下载说明/);
  });
});
