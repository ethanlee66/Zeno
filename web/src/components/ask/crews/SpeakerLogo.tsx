import { BotFigure } from "../../BotFigure";
import { ZenoLogo, type ZenoLogoProps } from "../../ZenoLogo";
import { useBot } from "./crewLooks";

/** Who answers in the thread around it: its bot, or Zeno. */
export function SpeakerLogo({ size = 28, ...zeno }: Omit<ZenoLogoProps, "look" | "ref">) {
  const { look } = useBot();
  if (!look) return <ZenoLogo size={size} {...zeno} />;
  const { busy, sign, pokeSignal, className } = zeno;
  return <BotFigure look={look} size={size} busy={busy} sign={sign} pokeSignal={pokeSignal} className={className} />;
}
