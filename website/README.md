# Zeno Official Website (`website/`)

Static marketing website for **Zeno**, built with React 19, TypeScript, Vite 6, Tailwind CSS v4, and Radix UI.

## Local Development & Build

```bash
cd website
pnpm install
pnpm dev      # http://127.0.0.1:5180
pnpm build    # Outputs static bundle to website/dist
pnpm preview  # http://127.0.0.1:4180
```

## Deploying on GitHub Pages (Main Open-Source Repository)

1. In the public GitHub repository, open **Settings → Pages → Build and deployment → Source** and select **GitHub Actions**.
2. Push to `main` (or trigger **Actions → Website (GitHub Pages) → Run workflow**).
3. `.github/workflows/pages.yml` automatically injects `VITE_GITHUB_REPO=${{ github.repository }}` during `pnpm build`, wiring the Topbar GitHub icon, Release download buttons (`/releases/latest`), and Footer documentation/license links to the active repository without hardcoding owner names in source files.

## Architecture Highlights

- `src/styles/tokens.css` & `src/index.css` — Single-source semantic design tokens (warm-paper light theme & layered charcoal dark theme).
- `src/components/InteractiveZenoLogo.tsx` — Spring-physics 3D eye-tracking, blinking, poke-reactive Zeno mascot mark.
- `src/components/demo/` — Living solar-crescent orbit backdrop & automated gesture-HUD cursor showcase:
  - `LivingOrbitCanvas.tsx` — 60fps breathing dawn corona, precessing 3D crescent orbits, comet trails, and parallax ember motes.
  - `demoScenario.ts` — Pure deterministic timeline function `deriveDemoSnapshot(ms, locale)` + `CURSOR_SEGMENTS` anchor sequence.
  - `useCursorDemo.ts` — Live DOM `[data-demo-target]` bounding-box measurement, quadratic Bezier wrist-arc interpolation, GPU `translate3d` cursor updates, off-screen `IntersectionObserver` pause, and `prefers-reduced-motion` support.
  - `HeroWorkbenchDemo.tsx` — Interactive Zeno App Window + Play/Pause/Restart, pointer-draggable timeline slider, and 4 chapter jump tabs.
- `src/i18n/copy.ts` — Complete `zh-CN` and `en` copy dictionary.
