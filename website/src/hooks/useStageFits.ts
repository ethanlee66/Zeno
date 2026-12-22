import { useEffect, useState } from "react";

/** Matches Tailwind's `lg`, where the pinned sections switch to two columns. */
const TWO_COLUMN_QUERY = "(min-width: 1024px)";

/** Height in svh terms, so collapsing mobile toolbars never flips the layout mid-scroll. */
function smallViewportHeight(): number {
  const probe = document.createElement("div");
  probe.style.cssText = "position:fixed;visibility:hidden;height:100svh";
  document.body.append(probe);
  const height = probe.offsetHeight;
  probe.remove();
  return height;
}

/** Whether a pinned stage has the viewport height its stacked or two-column layout needs. */
export function useStageFits(minStacked: number, minTwoColumn: number): boolean {
  const [fits, setFits] = useState(true);

  useEffect(() => {
    const sync = () => {
      const needed = window.matchMedia(TWO_COLUMN_QUERY).matches ? minTwoColumn : minStacked;
      setFits(smallViewportHeight() >= needed);
    };
    sync();
    window.addEventListener("resize", sync);
    return () => window.removeEventListener("resize", sync);
  }, [minStacked, minTwoColumn]);

  return fits;
}
