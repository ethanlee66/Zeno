import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { STANDARD_COLOR } from "../logo/themeColors.ts";
import { brandTokens, NEUTRAL } from "./tokens.ts";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const css = read("../../../web/src/theme.css");
function block(selector: string): Record<string, string> {
  const at = css.indexOf(`${selector} {`);
  assert.notEqual(at, -1, selector);
  return Object.fromEntries(
    [...css.slice(at, css.indexOf("\n}", at)).matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2]]),
  );
}
/** The console writes `rgb(1 2 3 / 0.4)`. */
const css2rn = (v = "") => v.trim().replace(/^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/, "rgba($1, $2, $3, $4)");
const root = block(":root");
const dark = block(':root[data-theme="dark"]');
const same = (
  ours: Record<string, string>,
  theirs: Record<string, string>,
  names: Record<string, string>,
  where: string,
) => {
  assert.deepEqual(Object.keys(ours).sort(), Object.keys(names).sort());
  for (const [key, name] of Object.entries(names)) {
    assert.equal(ours[key], css2rn(theirs[`--${name}`]), `${where} ${key}`);
  }
};

test("the phone's colours are the console's", () => {
  const neutral = {
    shell: "surface-shell",
    card: "surface-card",
    pill: "surface-pill",
    line: "border-default",
    strong: "border-strong",
    ink: "ink-primary",
    inkSoft: "ink-secondary",
    inkMuted: "ink-muted",
    live: "live-ink",
    danger: "danger-ink",
    dangerTint: "danger-tint",
    ai: "ai-ink",
  };
  const brand = {
    brand: "brand",
    brandPressed: "brand-active",
    brandInk: "brand-ink",
    onBrand: "on-brand",
    brandTint: "brand-tint",
    brandBorder: "brand-border",
    brandRing: "brand-ring",
  };
  same(NEUTRAL.light, root, neutral, "light");
  same(NEUTRAL.dark, { ...root, ...dark }, neutral, "dark");
  const standard = brandTokens(STANDARD_COLOR);
  same(standard.light, root, brand, "light");
  same(standard.dark, { ...root, ...dark }, brand, "dark");
});

test("every other colour gives the same set, in colours the phone can read", () => {
  const standard = brandTokens(STANDARD_COLOR);
  for (const accent of ["#2563eb", "#0d9468", "#ffe08a", "#000000", "#ffffff"]) {
    const own = brandTokens(accent);
    for (const part of ["light", "dark"] as const) {
      assert.deepEqual(Object.keys(own[part]).sort(), Object.keys(standard[part]).sort(), `${accent} ${part}`);
      for (const [key, value] of Object.entries(own[part])) {
        assert.match(value, /^(#[0-9a-f]{6}|rgba\(\d+, \d+, \d+, [\d.]+\))$/, `${accent} ${part} ${key}`);
      }
    }
  }
  assert.equal(brandTokens("#2563eb").light.brand, "#2563eb");
});

test("the phone draws the logo with the console's own files", () => {
  // This one only stands in for the console's; `crews.test.ts` compares what is drawn with it.
  const files = readdirSync(new URL("../logo", import.meta.url)).filter((file) => file !== "zenoLogoMotion.ts");
  assert.ok(files.includes("themeColors.ts") && files.includes("logoStyle.ts"));
  for (const file of files) assert.equal(read(`../logo/${file}`), read(`../../../web/src/logo/${file}`), file);
});
