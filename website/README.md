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

- `src/styles/tokens.css` & `src/index.css` — Single-source semantic design tokens (warm-porcelain light theme & layered charcoal dark theme).
- `src/components/InteractiveZenoLogo.tsx` — Spring-physics 3D eye-tracking, blinking, poke-reactive Zeno mascot mark.
- `src/hooks/useScrollStage.ts` — Scroll-driven stages: `usePinnable` (motion preference + viewport height), `useTrackProgress` (damped 0–1 progress of a sticky stage, frames only while settling), `scrollToTrackProgress`.
- `src/components/hero/` — The logo as a full-screen place, and the scroll flight into it:
  - `gravityScene.ts` — Canvas + DOM-chip simulation: routine messages burn up in the orb's atmosphere, important ones ride its rim; chips can be thrown with a mouse. Sleeps when off-screen or covered; one static frame under reduced motion.
  - `zenoFace.ts` — Orb, eyes and crescent, in the logo's proportions.
  - `ZenoHero.tsx` — Maps scroll progress to headline, camera, topbar colours and the workbench reveal.
- `src/components/sections/` — `SignalFunnelSection` and `DeliverablesSection` are pinned and disclose with scroll; every section falls back to its complete un-pinned layout under reduced motion or on short viewports.
- `src/components/demo/` — Automated gesture-HUD cursor showcase:
  - `demoScenario.ts` — Pure deterministic timeline function `deriveDemoSnapshot(ms, locale)` + `CURSOR_SEGMENTS` anchor sequence.
  - `useCursorDemo.ts` — Live DOM `[data-demo-target]` bounding-box measurement, quadratic Bezier wrist-arc interpolation, GPU `translate3d` cursor updates, off-screen `IntersectionObserver` pause, and `prefers-reduced-motion` support.
  - `HeroWorkbenchDemo.tsx` — Interactive Zeno App Window + Play/Pause/Restart, pointer-draggable timeline slider, and 4 chapter jump tabs.
- `src/i18n/copy.ts` — Complete `zh-CN` and `en` copy dictionary.
