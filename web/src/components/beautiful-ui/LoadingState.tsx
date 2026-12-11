// Beautiful UI (MIT), Copyright (c) 2026 Shane Levine.
// Upstream: 44a274e598395ab61e7c96c26fda2758780253b7; see README.md for integration changes.
const chevron = Array.from({ length: 9 }, (_, i) => ((i % 3) + Math.abs(Math.floor(i / 3) - 1)) * 90);

export default function LoadingState({ delays = chevron, dur = 650, round = false }: {
  delays?: (number | null)[]; dur?: number; round?: boolean;
} = {}) {
  return (
    <span aria-hidden className="grid shrink-0 grid-cols-[repeat(3,4px)] gap-[1.5px]">
      {delays.map((delay, i) => (
        <span
          key={i}
          className={`size-[4px] bg-ink ${round ? "rounded-full" : "rounded-[1px]"}`}
          style={{ opacity: delay === null ? 0.07 : 0.15, animation: delay === null ? "none" : `pixel-on ${dur}ms ease-in-out ${delay}ms infinite` }}
        />
      ))}
    </span>
  );
}
