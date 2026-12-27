import { useRef, useState, type PointerEvent } from "react";
import { SquareArrowOutUpRight, TriangleAlert } from "lucide-react";
import { useT } from "../i18n";
import { DayArc } from "./DayArc";
import { arcTicks } from "./arcGeometry";
import { QuickAdd } from "./QuickAdd";
import { RunningRow } from "./RunningRow";
import { clearNotice, itemKey, useTray } from "./store";
import type { DueItem } from "./types";
import { WaitingRow } from "./WaitingRow";

const MAX_WAITING = 6, MAX_RUNNING = 3;
const openAt = window.zenoDesktop?.panel?.open;

/** The window is as tall as the content; what does not fit on the display scrolls in the middle. */
function reportHeight(el: HTMLElement | null) {
  if (!el) return;
  const parts = [...el.querySelectorAll("[data-part]")];
  const watch = new ResizeObserver(() => window.zenoDesktop?.panel?.setHeight(Math.ceil(parts.reduce((sum, p) => sum + p.getBoundingClientRect().height, 0))));
  for (const p of parts) watch.observe(p);
  return () => watch.disconnect();
}

export function TrayPanel() {
  const t = useT().tray;
  const { attention, shown, settled, hops, notice } = useTray();
  const [picked, setPicked] = useState<{ shown: number; key: string } | null>(null);
  const [visited, setVisited] = useState<ReadonlySet<string>>(new Set());
  const [marked, setMarked] = useState<DueItem | null>(null);
  const eyes = useRef<SVGGElement>(null);

  const waiting = attention?.waiting ?? [], due = attention?.due ?? [], alerts = attention?.alerts ?? [], running = attention?.running ?? [];
  const open = waiting.filter((w) => !settled[itemKey(w)]);
  const openKeys = open.map(itemKey);
  const openKey = picked?.shown === shown && openKeys.includes(picked.key) ? picked.key : openKeys[0];
  if (openKey && !visited.has(openKey)) setVisited(new Set([...visited, openKey]));

  const now = new Date();
  const ticks = arcTicks(due), overdue = due.filter((d) => d.overdue).length;
  const clock = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  const next = marked ?? ticks.find((k) => !k.item.overdue && k.time >= clock)?.item ?? due.find((d) => !d.overdue) ?? due[0] ?? null;

  let title = t.clear;
  if (!attention) title = "Zeno";
  else if (open.length) title = t.waiting(open.length);
  else if (overdue || alerts.length) title = t.noneWaiting;

  // Written to the element: following the pointer is no reason to render.
  const look = (e: PointerEvent) => {
    const box = eyes.current?.ownerSVGElement && eyes.current.getBoundingClientRect();
    if (!box || !eyes.current) return;
    const dx = e.clientX - box.x - box.width / 2, dy = e.clientY - box.y - box.height / 2, far = Math.hypot(dx, dy) || 1, reach = Math.min(1, far / 60);
    eyes.current.style.transform = `translate(${((dx / far) * 5.5 * reach).toFixed(1)}px, ${((dy / far) * 5 * reach).toFixed(1)}px)`;
  };

  return (
    <div ref={reportHeight} className="tray flex h-full flex-col" onPointerMove={look} onPointerLeave={() => eyes.current?.style.removeProperty("transform")}>
      <header data-part className="tray-head shrink-0 px-4 pt-3.5 pb-3">
        <div className="flex h-9 items-center justify-between">
          <h1 className="flex items-baseline gap-2 text-xl font-semibold" aria-live="polite">
            {open.length > 0 && <span className="tray-count font-bold tabular-nums">{open.length}</span>}{title}
          </h1>
          <button type="button" aria-label={t.openZeno} onClick={() => openAt?.()} className="grid size-7 place-items-center rounded-lg outline-white! hover:bg-white/15">
            <SquareArrowOutUpRight className="size-4" strokeWidth={1.8} aria-hidden="true" />
          </button>
        </div>
        <DayArc
          now={now} ticks={ticks} marked={next} happy={Boolean(attention) && !open.length} shown={shown} hops={hops} eyes={eyes}
          onMark={setMarked} onOpen={(d) => openAt?.(d.action)}
        />
        {next && (
          <div className="flex h-5 justify-between gap-3 text-sub">
            <button type="button" className="min-w-0 truncate rounded-sm outline-white!" title={next.title} onClick={() => openAt?.(next.action)}>
              {next.time && <span className="mr-1.5 font-semibold tabular-nums">{next.time}</span>}{next.title}
            </button>
            {overdue > 0 && <button type="button" className="shrink-0 rounded-sm font-medium outline-white!" onClick={() => openAt?.("open-queue")}>{t.overdue(overdue)}</button>}
          </div>
        )}
      </header>
      <main className="min-h-0 flex-1 overflow-x-hidden overflow-y-auto">
        <div data-part className="px-2 pt-1.5">
          {waiting.slice(0, MAX_WAITING).map((w) => {
            const key = itemKey(w);
            return (
              <WaitingRow
                key={key} item={w} open={key === openKey} wasOpen={visited.has(key)} settled={Boolean(settled[key])}
                onOpen={() => setPicked({ shown, key })}
              />
            );
          })}
          {waiting.length > MAX_WAITING && <More n={waiting.length - MAX_WAITING} />}
          {open.length > 0 && running.length > 0 && <div className="tray-rule" />}
          {running.slice(0, MAX_RUNNING).map((r) => <RunningRow key={JSON.stringify(r.action)} item={r} />)}
          {running.length > MAX_RUNNING && <More n={running.length - MAX_RUNNING} />}
          {alerts.length > 0 && open.length + running.length > 0 && <div className="tray-rule" />}
          {alerts.map((a) => (
            <button key={a.title} type="button" className="tray-row min-h-9 text-sub text-amber-800" title={a.title} onClick={() => openAt?.(a.action ?? undefined)}>
              <TriangleAlert className="size-4 shrink-0" strokeWidth={1.8} aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{a.title}</span><span className="shrink-0 font-semibold">{t.fix}</span>
            </button>
          ))}
        </div>
      </main>
      <footer data-part className="shrink-0 px-2 pt-2 pb-2">
        {notice && (
          <div key={notice.id} role="status" className="tray-notice flex items-start justify-between gap-3 px-2 pb-2 text-xs" onAnimationEnd={clearNotice}>
            <span className={notice.tone === "error" ? "text-rose-700" : "text-stone-600"}>{notice.text}</span>
            {notice.action && <button type="button" className="shrink-0 font-semibold text-brand-ink" onClick={() => { clearNotice(); notice.action?.run(); }}>{notice.action.label}</button>}
          </div>
        )}
        <QuickAdd />
      </footer>
    </div>
  );
}

function More({ n }: { n: number }) {
  const t = useT().tray;
  return <button type="button" className="tray-row min-h-8 pl-[33px]! text-xs text-stone-500" onClick={() => openAt?.("open-queue")}>{t.more(n)}</button>;
}
