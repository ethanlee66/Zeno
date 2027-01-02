import { useRef, useState, type PointerEvent } from "react";
import { botSize, centred, lineFromHand, placeBot, roomAt, type Line, type Point } from "../../logo/logoLine";
import type { Drawn } from "../../logo/logoStyle";

type Gesture =
  | { kind: "draw"; raw: Array<{ x: number; y: number; press: number }>; length: number; at: number }
  | { kind: "bot"; from: { x: number; y: number }; moved: boolean };

/** Where a pointer is in the 100 × 100 square of a look. */
function placeOf(e: PointerEvent<HTMLElement>) {
  const box = e.currentTarget.getBoundingClientRect(), inside = (v: number) => Math.min(95, Math.max(5, v));
  return { x: inside(((e.clientX - box.left) / box.width) * 100), y: inside(((e.clientY - box.top) / box.height) * 100) };
}

/** A drawing board: takes a new line, and lets the body be dragged. `board` goes on the element; `moved` is what a drag would give. */
export function useDrawing({ drawn, draggable = true, onStart, onStroke, onDrawn, onPoke }: {
  drawn: Drawn;
  /** Whether the body can be taken hold of. */
  draggable?: boolean;
  onStart?: () => void;
  /** The line a hand is drawing; null: the hand let go. */
  onStroke: (next: { line: Line; tip: Point } | null) => void;
  onDrawn: (next: Drawn) => void;
  onPoke: () => void;
}) {
  const gesture = useRef<Gesture | null>(null);
  const [moved, setMoved] = useState<Drawn | null>(null);

  const onPointerDown = (e: PointerEvent<HTMLElement>) => {
    if (e.button) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    const p = placeOf(e), { bot } = drawn;
    const onBot = draggable && Math.hypot(p.x - bot.x, p.y - bot.y) < bot.r;
    gesture.current = onBot ? { kind: "bot", from: p, moved: false } : { kind: "draw", raw: [{ ...p, press: 1 }], length: 0, at: e.timeStamp };
    onStart?.();
  };
  const onPointerMove = (e: PointerEvent<HTMLElement>) => {
    const g = gesture.current;
    if (!g) return;
    const p = placeOf(e);
    if (g.kind === "bot") {
      if (!g.moved && Math.hypot(p.x - g.from.x, p.y - g.from.y) < 2) return;
      g.moved = true;
      const edge = (v: number) => Math.min(80, Math.max(20, v));
      const x = edge(drawn.bot.x + p.x - g.from.x), y = edge(drawn.bot.y + p.y - g.from.y);
      setMoved({ line: drawn.line, bot: { x, y, r: botSize(roomAt(drawn.line, x, y)) } });
      return;
    }
    const last = g.raw[g.raw.length - 1]!, way = Math.hypot(p.x - last.x, p.y - last.y);
    if (way < 0.8) return;
    // Slow strokes are thick, quick ones thin.
    const press = last.press + (Math.min(1.4, Math.max(0.55, 1.4 - (way / Math.max(1, e.timeStamp - g.at)) * 3)) - last.press) * 0.18;
    g.raw.push({ ...p, press });
    g.length += way;
    g.at = e.timeStamp;
    if (g.length > 5) onStroke({ line: lineFromHand(g.raw), tip: [p.x, p.y] });
  };
  const letGo = () => {
    gesture.current = null;
    onStroke(null);
    setMoved(null);
  };
  const onPointerUp = () => {
    const g = gesture.current;
    if (!g) return;
    letGo();
    if (g.kind === "bot" && g.moved && moved) onDrawn(moved);
    else if (g.kind === "draw" && g.length > 16) {
      const line = centred(lineFromHand(g.raw));
      onDrawn({ line, bot: placeBot(line) });
    } else onPoke();
  };
  return { moved, board: { onPointerDown, onPointerMove, onPointerUp, onPointerCancel: letGo, className: "cursor-crosshair touch-none" } };
}
