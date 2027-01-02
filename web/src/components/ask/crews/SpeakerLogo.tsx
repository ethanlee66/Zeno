import { BotFigure } from "../../BotFigure";
import { ZenoLogo, type ZenoLogoProps } from "../../ZenoLogo";
import { useBot } from "./crewLooks";

/** Who answers in the thread around it: its bot, or Zeno. A bot has no tile, so it is drawn a little larger on the same place. */
export function SpeakerLogo({ size = 28, ...zeno }: Omit<ZenoLogoProps, "look" | "ref">) {
  const { look } = useBot();
  if (!look) return <ZenoLogo size={size} {...zeno} />;
  const { busy, sign, pokeSignal, className } = zeno;
  return <span className={className} style={{ display: "block", margin: size * -0.07 }}><BotFigure look={look} size={Math.round(size * 1.14)} busy={busy} sign={sign} pokeSignal={pokeSignal} /></span>;
}
