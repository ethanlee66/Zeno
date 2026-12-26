import { FlaskConical } from "lucide-react";
import { useT } from "../i18n";
import { useCopyFeedback } from "../utils/common";
import { Button, CopyIcon, Popover, PopoverContent, PopoverTrigger, Tooltip } from "./ui";

const WELCOME_DISMISSED_KEY = "zeno.welcome.dismissed";
const REAL_COMMAND = "zeno-server";

export function readWelcomeDismissed(): boolean {
  try { return window.localStorage.getItem(WELCOME_DISMISSED_KEY) === "1"; } catch { return false; }
}

export function writeWelcomeDismissed(dismissed: boolean) {
  try {
    if (dismissed) window.localStorage.setItem(WELCOME_DISMISSED_KEY, "1");
    else window.localStorage.removeItem(WELCOME_DISMISSED_KEY);
  } catch { /* storage unavailable */ }
}

export function OnboardingCommandLine({ command }: { command: string }) {
  const t = useT().onboarding.welcome;
  const { copied, copy } = useCopyFeedback();
  return (
    <div className="flex items-center gap-2 rounded-lg bg-stone-900 py-1 pr-1 pl-3 font-mono text-xs text-stone-100">
      <span className="select-none text-stone-500">$</span>
      <span className="min-w-0 flex-1 truncate">{command}</span>
      <Tooltip content={copied ? t.copied : t.copy}>
        <Button variant="ghost" size="icon-xs" onClick={() => copy(command)} aria-label={t.copy} className="text-stone-300 hover:bg-stone-700 hover:text-white">
          <CopyIcon copied={copied} checkClassName="text-emerald-400" />
        </Button>
      </Tooltip>
    </div>
  );
}

/** Slim in-flow banner (not fixed) so it pushes content down instead of overlapping on narrow screens. */
export function DemoBanner() {
  const t = useT().onboarding.demo;
  return (
    <div role="status" className="flex shrink-0 flex-wrap items-center justify-center gap-x-2 gap-y-0.5 border-b border-brand-border/80 bg-brand-tint/70 px-3 py-1.5 text-center text-xs text-brand-ink">
      <FlaskConical className="h-3.5 w-3.5 shrink-0 text-brand" />
      <span className="min-w-0">{t.banner}</span>
      <Popover>
        <PopoverTrigger asChild>
          <button type="button" className="font-medium underline underline-offset-2 hover:text-brand-hover">{t.howTo}</button>
        </PopoverTrigger>
        <PopoverContent align="center" className="w-80 max-w-[calc(100vw-2rem)] space-y-2 p-3">
          <p className="text-xs leading-relaxed text-stone-600">{t.howToBody}</p>
          <OnboardingCommandLine command={REAL_COMMAND} />
        </PopoverContent>
      </Popover>
    </div>
  );
}
