import { useLayoutEffect, useRef, type ReactNode } from "react";

/** Tab row of a settings page (tabs, then the open tab's actions): stays at the top while the page scrolls below it. Must be the page's first child.
 *  Opening another tab (`tab` changes) starts that tab at its top. */
export function SettingsTabBar({ tab, children }: { tab: string; children: ReactNode }) {
  const bar = useRef<HTMLDivElement>(null);
  const shown = useRef(tab);
  useLayoutEffect(() => {
    if (shown.current === tab) return;
    shown.current = tab;
    bar.current?.closest("[data-settings-scroller]")?.scrollTo({ top: 0 });
  }, [tab]);
  // The negative offsets cancel the scroller's padding, so nothing shows above the row while scrolling.
  return (
    <div
      ref={bar} data-settings-tabs
      className="sticky -top-4 z-20 flex flex-wrap items-center justify-between gap-2 -mx-4 -mt-4 mb-2 bg-white px-4 pt-4 pb-2 after:pointer-events-none after:absolute after:inset-x-0 after:top-full after:h-2 after:bg-linear-to-b after:from-(--surface-card) after:to-transparent sm:-top-5 sm:-mx-5 sm:-mt-5 sm:px-5 sm:pt-5"
    >
      {children}
    </div>
  );
}
