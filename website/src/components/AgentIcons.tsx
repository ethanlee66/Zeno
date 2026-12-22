import { useId } from "react";
import { Zap } from "lucide-react";

/** Brand marks of the supported agents. Claude, Antigravity and OpenCode match the console (`engineDisplay.tsx`). */
export type AgentKind = "claude" | "codex" | "antigravity" | "opencode" | "fast";

interface GlyphProps {
  size: number;
  className: string;
}

const AGY_ARCH_PATH = [
  "M12 3.1",
  "C14.2 3.1 15.7 5.5 17.4 12.0",
  "C18.4 15.8 19.4 18.5 21.1 20.3",
  "C21.7 20.9 21.1 21.7 20.1 21.3",
  "C18.7 20.7 17.5 18.8 16.4 16.6",
  "C15.2 14.3 13.8 13.3 12.0 13.3",
  "C10.2 13.3 8.8 14.3 7.6 16.6",
  "C6.5 18.8 5.3 20.7 3.9 21.3",
  "C2.9 21.7 2.3 20.9 2.9 20.3",
  "C4.6 18.5 5.6 15.8 6.6 12.0",
  "C8.3 5.5 9.8 3.1 12.0 3.1Z",
].join(" ");

const AGY_GRADS: Array<[string, string, Array<[string, string, string?]>]> = [
  ["coral", "translate(14.8 4.8) scale(7.6 7.0)", [["0%", "#F65E44"], ["55%", "#F65E44", "0.72"], ["100%", "#F65E44", "0"]]],
  ["amber", "translate(11.2 3.6) scale(6.2 5.4)", [["0%", "#F8B133"], ["55%", "#F8B133", "0.65"], ["100%", "#F8B133", "0"]]],
  ["green", "translate(7.8 7.4) scale(6.4 6.2)", [["0%", "#36C25B", "0.92"], ["55%", "#36C25B", "0.48"], ["100%", "#36C25B", "0"]]],
  ["cyan", "translate(4.8 19.2) scale(6.8 6.8)", [["0%", "#62ACFF", "0.85"], ["100%", "#3E8CF9", "0"]]],
];

function AntigravityGlyph({ size, className }: GlyphProps) {
  const uid = useId();
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
      <defs>
        <clipPath id={`${uid}-clip`}>
          <path d={AGY_ARCH_PATH} />
        </clipPath>
        {AGY_GRADS.map(([key, transform, stops]) => (
          <radialGradient key={key} id={`${uid}-${key}`} cx="0" cy="0" r="1" gradientUnits="userSpaceOnUse" gradientTransform={transform}>
            {stops.map(([offset, color, opacity]) => (
              <stop key={offset} offset={offset} stopColor={color} stopOpacity={opacity} />
            ))}
          </radialGradient>
        ))}
      </defs>
      <g clipPath={`url(#${uid}-clip)`}>
        <rect width="24" height="24" fill="#3E8CF9" />
        {["cyan", "green", "amber", "coral"].map((key) => (
          <rect key={key} width="24" height="24" fill={`url(#${uid}-${key})`} />
        ))}
      </g>
    </svg>
  );
}

function ClaudeGlyph({ size, className }: GlyphProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="var(--icon-claude)" aria-hidden="true" className={`shrink-0 ${className}`}>
      <path d="m4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z" />
    </svg>
  );
}

function CodexGlyph({ size, className }: GlyphProps) {
  const uid = useId();
  return (
    <svg width={size} height={size} viewBox="2 2 20 20" fill="none" aria-hidden="true" className={`shrink-0 ${className}`}>
      <defs>
        <linearGradient id={uid} x1="12" x2="12" y1="3" y2="21" gradientUnits="userSpaceOnUse">
          <stop stopColor="#B1A7FF" />
          <stop offset="0.5" stopColor="#7A9DFF" />
          <stop offset="1" stopColor="#3941FF" />
        </linearGradient>
      </defs>
      <path fill={`url(#${uid})`} d="M9.064 3.344a4.578 4.578 0 012.285-.312c1 .115 1.891.54 2.673 1.275.01.01.024.017.037.021a.09.09 0 00.043 0 4.55 4.55 0 013.046.275l.047.022.116.057a4.581 4.581 0 012.188 2.399c.209.51.313 1.041.315 1.595a4.24 4.24 0 01-.134 1.223.123.123 0 00.03.115c.594.607.988 1.33 1.183 2.17.289 1.425-.007 2.71-.887 3.854l-.136.166a4.548 4.548 0 01-2.201 1.388.123.123 0 00-.081.076c-.191.551-.383 1.023-.74 1.494-.9 1.187-2.222 1.846-3.711 1.838-1.187-.006-2.239-.44-3.157-1.302a.107.107 0 00-.105-.024c-.388.125-.78.143-1.204.138a4.441 4.441 0 01-1.945-.466 4.544 4.544 0 01-1.61-1.335c-.152-.202-.303-.392-.414-.617a5.81 5.81 0 01-.37-.961 4.582 4.582 0 01-.014-2.298.124.124 0 00.006-.056.085.085 0 00-.027-.048 4.467 4.467 0 01-1.034-1.651 3.896 3.896 0 01-.251-1.192 5.189 5.189 0 01.141-1.6c.337-1.112.982-1.985 1.933-2.618.212-.141.413-.251.601-.33.215-.089.43-.164.646-.227a.098.098 0 00.065-.066 4.51 4.51 0 01.829-1.615 4.535 4.535 0 011.837-1.388zm3.482 10.565a.637.637 0 000 1.272h3.636a.637.637 0 100-1.272h-3.636zM8.462 9.23a.637.637 0 00-1.106.631l1.272 2.224-1.266 2.136a.636.636 0 101.095.649l1.454-2.455a.636.636 0 00.005-.64L8.462 9.23z" />
    </svg>
  );
}

function OpenCodeGlyph({ size, className }: GlyphProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" className={`shrink-0 text-ink ${className}`}>
      <path fillRule="evenodd" clipRule="evenodd" d="M4 3h16v18H4V3Zm3.5 3.5v11h9v-11h-9Z" />
      <rect x="9.5" y="10.5" width="5" height="7" fillOpacity="0.45" />
    </svg>
  );
}

export function AgentIcon({ kind, size, className = "" }: { kind: AgentKind; size: number; className?: string }) {
  switch (kind) {
    case "claude":
      return <ClaudeGlyph size={size} className={className} />;
    case "codex":
      return <CodexGlyph size={size} className={className} />;
    case "antigravity":
      return <AntigravityGlyph size={size} className={className} />;
    case "opencode":
      return <OpenCodeGlyph size={size} className={className} />;
    case "fast":
      return <Zap size={size} aria-hidden="true" className={`shrink-0 fill-current text-dom-personal ${className}`} />;
  }
}
