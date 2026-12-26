import { createContext, useContext, type ReactNode } from "react";
import native, { type SpreadPage } from "../modules/zeno-link/src/ZenoLink";
import { t } from "./i18n";
import { findCard, hasTalk, type Snapshot } from "./logic/model.ts";
import type { Route } from "./nav";
import { IconButton } from "./ui";

/** Whether the open page takes the whole unfolded screen; null while there is no room for the list beside it. */
export const Spread = createContext<{ on: boolean; set: (on: boolean) => void } | null>(null);

/** Whose choice counts: conversations and to-dos each keep their own. What is opened from one of them keeps its width. */
export function spreadPage(stack: Route[], data: Snapshot | null): SpreadPage | null {
  if (holdsTalk(stack, data)) return "talk";
  return stack.some((route) => route.kind === "todo") ? "todo" : null;
}
const holdsTalk = (stack: Route[], data: Snapshot | null): boolean =>
  stack.some((route) => {
    if (route.kind === "chat" || route.kind === "child") return true;
    if (route.kind !== "card" || !data) return false;
    const card = findCard(data, route.id);
    return Boolean(card && hasTalk(card));
  });

export function SpreadButton(): ReactNode {
  const spread = useContext(Spread);
  if (!spread) return null;
  const { on, set } = spread;
  return (
    <IconButton
      name={on ? "beside" : "spread"}
      label={on ? t.chat.beside : t.chat.spread}
      onPress={() => {
        native.haptic("tick");
        set(!on);
      }}
    />
  );
}
