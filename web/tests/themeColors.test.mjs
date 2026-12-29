import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const kept = new Map();
globalThis.localStorage = { getItem: (key) => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, String(value)), removeItem: (key) => kept.delete(key) };

const { STANDARD_COLOR, contrast, themeColors } = await load("src/logo/themeColors.ts");
const { DEFAULT_LOGO, LOGO_PRESETS, TILE_COLORS, decodeLogo, encodeLogo } = await load("src/logo/logoStyle.ts");
const { readAppearancePrefs, themeCss } = await load("src/utils/appearance.ts");

test("any colour gives a theme that can be read", () => {
  const steps = [0, 51, 102, 153, 204, 255].map((v) => v.toString(16).padStart(2, "0"));
  for (const r of steps) for (const g of steps) for (const b of steps) {
    const hex = `#${r}${g}${b}`, { light, dark, logo } = themeColors(hex);
    assert.doesNotMatch(JSON.stringify([light, dark, logo]), /NaN|undefined|Infinity/, hex);
    assert.ok(contrast(light.brand, light["on-brand"]) >= 3.7, `${hex} light button`);
    assert.ok(contrast(light["brand-ink"], "#ffffff") >= 5, `${hex} light text`);
    assert.ok(contrast(dark.brand, dark["on-brand"]) >= 3.3, `${hex} dark button`);
    assert.ok(contrast(dark["brand-ink"], "#1c1e26") >= 4.5, `${hex} dark text`);
    assert.ok(contrast(logo["logo-bg-mid"], "#ffffff") >= 3.7, `${hex} menu bar panel`);
  }
});

test("a colour that can be read stays as it was picked", () => {
  for (const hex of ["#1a1d22", "#0d8a62", "#2059dd", "#7a1fd0"]) assert.equal(themeColors(hex).light.brand, hex);
});

test("the standard colour leaves theme.css alone, every other one overrides it for light and dark", () => {
  assert.equal(themeCss(STANDARD_COLOR), "");
  assert.match(themeCss("#2059dd"), /^:root:root\{--brand:#2059dd;[^{}]+\}:root:root\[data-theme="dark"\]\{--brand:#[0-9a-f]{6};[^{}]+\}$/);
});

test("an accent chosen before the two were one goes into the logo, once", () => {
  const read = (accent, logo) => {
    kept.clear();
    kept.set("zeno.pref.accent", accent);
    if (logo) kept.set("zeno.pref.logo", logo);
    const { tile } = readAppearancePrefs().logo;
    assert.equal(kept.has("zeno.pref.accent"), false);
    assert.equal(decodeLogo(kept.get("zeno.pref.logo")).tile, tile);
    return tile;
  };
  const following = encodeLogo(DEFAULT_LOGO).replace(/^z3-/, "z2-").replace("-10-", "-1-").replace("ef4023", "accent");
  assert.equal(read("cobalt"), TILE_COLORS.cobalt);
  assert.equal(read("vermilion"), STANDARD_COLOR);
  assert.equal(read("emerald", following), TILE_COLORS.emerald);
  assert.equal(read("charcoal", encodeLogo(LOGO_PRESETS.heart)), LOGO_PRESETS.heart.tile, "a colour the logo already had wins");
});
