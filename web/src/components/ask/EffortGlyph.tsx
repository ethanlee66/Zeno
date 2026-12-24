import { effortDepth } from "./engineDisplay";

const BLADES = 6, RIM = 6.4;
const point = (r: number, i: number): [number, number] => {
  const a = (i / BLADES) * Math.PI * 2 - 0.3;
  return [r * Math.cos(a), r * Math.sin(a)];
};

/** Small aperture for triggers and cards: the wider it is open, the deeper the reasoning. */
export function EffortGlyph({ effort, size = 15 }: { effort: string; size?: number }) {
  const r = Math.max(0.5, 1.5 + effortDepth(effort) * 3.8);
  const hole = Array.from({ length: BLADES }, (_, i) => point(r, i));
  const edges = hole.map(([x, y], i) => {
    // Each blade edge runs on from one side of the hole to the rim.
    const [px, py] = hole[(i + BLADES - 1) % BLADES], len = Math.hypot(x - px, y - py), ux = (x - px) / len, uy = (y - py) / len;
    const b = x * ux + y * uy, reach = -b + Math.sqrt(b * b - (x * x + y * y - RIM * RIM));
    return `M${x} ${y}L${x + ux * reach} ${y + uy * reach}`;
  }).join("");
  return (
    <svg width={size} height={size} viewBox="-8 -8 16 16" aria-hidden="true" className="shrink-0">
      <circle r={RIM + 0.5} fill="none" stroke="var(--brand)" strokeWidth="1.5" />
      <path d={edges} stroke="currentColor" strokeWidth="0.9" opacity="0.5" />
      <polygon points={hole.map((p) => p.join(",")).join(" ")} fill="var(--effort-core)" />
    </svg>
  );
}
