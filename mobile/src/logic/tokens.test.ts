import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { STANDARD_COLOR } from "./themeColors.ts";
import { accentTokens, isAccent, NEUTRAL } from "./tokens.ts";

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
  const logo = {
    bg0: "logo-bg-start",
    bg1: "logo-bg-mid",
    bg2: "logo-bg-end",
    glow0: "logo-glow-start",
    glow1: "logo-glow-mid",
    moon0: "logo-crescent-start",
    moon1: "logo-crescent-mid",
    moon2: "logo-crescent-end",
    shadow: "logo-shadow",
  };
  same(NEUTRAL.light, root, neutral, "light");
  same(NEUTRAL.dark, { ...root, ...dark }, neutral, "dark");
  const standard = accentTokens(STANDARD_COLOR);
  same(standard.light, root, brand, "light");
  same(standard.dark, { ...root, ...dark }, brand, "dark");
  same(standard.logo, root, logo, "logo");
});

test("every other colour gives the same set, in colours the phone can read", () => {
  const standard = accentTokens(STANDARD_COLOR);
  for (const accent of ["#2563eb", "#0d9468", "#ffe08a", "#000000", "#ffffff"]) {
    const own = accentTokens(accent);
    for (const part of ["light", "dark", "logo"] as const) {
      assert.deepEqual(Object.keys(own[part]).sort(), Object.keys(standard[part]).sort(), `${accent} ${part}`);
      for (const [key, value] of Object.entries(own[part])) {
        assert.match(value, /^(#[0-9a-f]{6}|rgba\(\d+, \d+, \d+, [\d.]+\))$/, `${accent} ${part} ${key}`);
      }
    }
  }
  assert.equal(accentTokens("#2563eb").light.brand, "#2563eb");
});

test("the phone works out its colours with the console's own file", () => {
  assert.equal(read("./themeColors.ts"), read("../../../web/src/utils/themeColors.ts"));
});

test("a theme colour is #rrggbb in lower case, never one of the old names", () => {
  assert.ok(isAccent(STANDARD_COLOR) && isAccent("#2563eb"));
  for (const bad of ["cobalt", "#fff", "#12345g", "#EF4023", "#2563eb\n", "", null, 3]) assert.ok(!isAccent(bad), String(bad));
});
