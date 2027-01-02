import type { ReactNode } from "react";
import { lineOf } from "../../logo/logoLine";
import type { Drawn } from "../../logo/logoStyle";
import { cn } from "../../utils/cn";
import { PICKED } from "./Swatches";

/** Close to the face: the body alone shows a material, and the line is hidden behind it. */
export const CLOSE_UP: Drawn = { line: lineOf("M50 50L50 51", 1), bot: { x: 50, y: 50, r: 38.5 } };

/** What can be chosen about a look stands in rows; `height` is that of what the label stands beside. */
export const LookRows = ({ className, children }: { className?: string; children: ReactNode }) => (
  <div className={cn("grid grid-cols-[auto_minmax(0,1fr)] content-start gap-5", className)}>{children}</div>
);

export function LookRow({ label, height, children }: { label: string; height: string; children: ReactNode }) {
  return (
    <>
      <span className={cn("flex items-center text-xs text-stone-500", height)}>{label}</span>
      {children}
    </>
  );
}

/** Something to choose by its picture. */
export function Choice({ name, active, onPick, shape, children }: { name: string; active: boolean; onPick: () => void; shape: string; children: ReactNode }) {
  return (
    <button type="button" role="radio" aria-checked={active} onClick={onPick} className="group flex flex-col items-center gap-2 rounded-lg text-xs">
      <span className={cn("block transition-transform", shape, active ? PICKED : "group-hover:scale-105")}>{children}</span>
      <span className={cn("transition-colors", active ? "font-medium text-stone-900" : "text-stone-500 group-hover:text-stone-900")}>{name}</span>
    </button>
  );
}
