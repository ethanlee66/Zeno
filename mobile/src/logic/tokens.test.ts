import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { ACCENTS, BRAND, LOGO, NEUTRAL } from "./tokens.ts";

const css = readFileSync(new URL("../../../web/src/theme.css", import.meta.url), "utf8");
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
  for (const accent of ACCENTS) {
    const own = accent === "vermilion" ? {} : block(`:root[data-accent="${accent}"]`);
    const ownDark = accent === "vermilion" ? {} : block(`:root[data-theme="dark"][data-accent="${accent}"]`);
    same(BRAND.light[accent], { ...root, ...own }, brand, `light ${accent}`);
    same(BRAND.dark[accent], { ...root, ...own, ...dark, ...ownDark }, brand, `dark ${accent}`);
    same(LOGO[accent], { ...root, ...own }, logo, accent);
  }
});
