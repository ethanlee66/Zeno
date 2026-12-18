import { useEffect, useState } from "react";
import { CheckCheck, Cpu, FlaskConical, Inbox, ListChecks, Settings2, Terminal, X } from "lucide-react";
import { fetchBrainSettings } from "../api";
import { LOCALE_NAMES, LOCALES, useLocale, useT, type Locale } from "../i18n";
import type { BrainProviderInfo } from "../types";
import { useCopyFeedback } from "../utils/common";
import { StatusDot } from "./FormBits";
import { Button, CopyIcon, Dialog, DialogContent, DialogDescription, DialogTitle, Popover, PopoverContent, PopoverTrigger, SegmentedControl, Skeleton, Tooltip } from "./ui";
import { ZenoLogo } from "./ZenoLogo";

const WELCOME_DISMISSED_KEY = "zeno.welcome.dismissed";
const DEMO_COMMAND = "zeno-server --demo";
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

function CommandLine({ command }: { command: string }) {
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

type EngineState = { state: "loading" } | { state: "error" } | { state: "ok"; providers: BrainProviderInfo[] };

function DetectedEngines() {
  const t = useT().onboarding.welcome;
  const [engines, setEngines] = useState<EngineState>({ state: "loading" });
  useEffect(() => {
    let cancelled = false;
    fetchBrainSettings()
      .then((res) => { if (!cancelled) setEngines({ state: "ok", providers: (res.providers ?? []).filter((p) => p.id !== "custom") }); })
      .catch(() => { if (!cancelled) setEngines({ state: "error" }); });
    return () => { cancelled = true; };
  }, []);

  return (
    <div className="space-y-1.5">
      <div className="text-xs font-medium text-stone-500">{t.engines}</div>
      {engines.state === "loading" ? (
        <div className="flex flex-wrap gap-1.5" aria-label={t.enginesLoading}><Skeleton className="h-6 w-28 rounded-full" /><Skeleton className="h-6 w-24 rounded-full" /></div>
      ) : engines.state === "error" ? (
        <p className="text-xs text-stone-400">{t.enginesFailed}</p>
      ) : (
        <>
          <div className="flex flex-wrap gap-1.5">
            {engines.providers.map((p) => (
              <Tooltip key={p.id} content={p.installed ? (p.version || t.installed) : t.notDetected}>
                <span className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-medium ring-1 ${p.installed ? "bg-emerald-50 text-emerald-800 ring-emerald-200" : "bg-stone-50 text-stone-400 ring-stone-200"}`}>
                  <StatusDot ok={p.installed} />{p.label}
                </span>
              </Tooltip>
            ))}
          </div>
          {!engines.providers.some((p) => p.installed) && <p className="text-xs leading-relaxed text-amber-700">{t.enginesNone}</p>}
        </>
      )}
    </div>
  );
}

const PITCH_ICONS = [Inbox, ListChecks, CheckCheck];

/** First-run welcome: one panel, no wizard. `onDismiss` persists; `onSetup` only hides it for this session. */
export function WelcomePanel({ open, isDesktop = false, onSetup, onSetupBrain, onSetupRunner, onDismiss, onHide }: {
  open: boolean; isDesktop?: boolean; onSetup: () => void; onSetupBrain?: () => void; onSetupRunner?: () => void; onDismiss: () => void; onHide: () => void;
}) {
  const t = useT().onboarding.welcome;
  const { locale, setLocale } = useLocale();
  const [showDemo, setShowDemo] = useState(false);

  return (
    <Dialog open={open} onOpenChange={(o) => { if (!o) onHide(); }}>
      <DialogContent aria-label={t.aria} className="max-h-[calc(100dvh-2rem)] max-w-lg overflow-y-auto">
        <div className="relative space-y-5 p-5 sm:p-6">
          <Tooltip content={t.close}>
            <Button variant="ghost" size="icon-sm" onClick={onHide} aria-label={t.close} className="absolute top-3 right-3 text-stone-400"><X className="h-4 w-4" /></Button>
          </Tooltip>
          <div className="zeno-stagger-up flex items-start gap-3 pr-8">
            <ZenoLogo size={40} initialReaction="happy_orbit" className="shrink-0" />
            <div className="min-w-0 space-y-0.5">
              <DialogTitle className="text-base font-semibold tracking-tight text-stone-900">{t.title}</DialogTitle>
              <DialogDescription className="text-xs leading-relaxed text-stone-500">{t.subtitle}</DialogDescription>
            </div>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-medium text-stone-500">{t.language}</span>
            <SegmentedControl<Locale> value={locale} onChange={(l) => void setLocale(l)} options={LOCALES.map((l) => ({ value: l, label: LOCALE_NAMES[l] }))} />
          </div>

          <ol className="space-y-2.5">
            {t.pitch.map((p, i) => {
              const Icon = PITCH_ICONS[i] ?? Inbox;
              return (
                <li key={i} className="flex items-start gap-2.5">
                  <span className="mt-0.5 flex h-6 w-6 shrink-0 items-center justify-center rounded-lg bg-stone-100 text-stone-600"><Icon className="h-3.5 w-3.5" /></span>
                  <div className="min-w-0 text-xs leading-relaxed">
                    <span className="font-semibold text-stone-800">{p.title}</span>
                    <span className="text-stone-500"> — {p.body}</span>
                  </div>
                </li>
              );
            })}
          </ol>

          <DetectedEngines />

          <div className="space-y-2.5 border-t border-stone-100 pt-4">
            <div className="space-y-1.5">
              <Button variant="primary" size="md" className="w-full" onClick={onSetup}><Settings2 className="h-3.5 w-3.5" />{t.setup}</Button>
              <p className="text-center text-xs text-stone-400">{t.setupHint}</p>
            </div>
            {(onSetupBrain || onSetupRunner) && (
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                {onSetupBrain && (
                  <Button variant="secondary" size="sm" className="w-full" onClick={onSetupBrain}><Cpu className="h-3.5 w-3.5" />{t.setupBrain}</Button>
                )}
                {onSetupRunner && (
                  <Button variant="secondary" size="sm" className="w-full" onClick={onSetupRunner}><Terminal className="h-3.5 w-3.5" />{t.setupRunner}</Button>
                )}
              </div>
            )}
            {!isDesktop && (
              <>
                <Button variant="ghost" size="sm" className="w-full text-stone-500" onClick={() => setShowDemo((v) => !v)} aria-expanded={showDemo}><FlaskConical className="h-3.5 w-3.5" />{t.demo}</Button>
                {showDemo && (
                  <div className="zeno-detail-enter space-y-1.5">
                    <p className="text-xs leading-relaxed text-stone-500">{t.demoHint}</p>
                    <CommandLine command={DEMO_COMMAND} />
                  </div>
                )}
              </>
            )}
            <div className="text-center">
              <button type="button" onClick={onDismiss} className="text-xs text-stone-400 underline-offset-2 transition hover:text-stone-700 hover:underline">{t.dismiss}</button>
            </div>
          </div>
        </div>
      </DialogContent>
    </Dialog>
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
          <CommandLine command={REAL_COMMAND} />
        </PopoverContent>
      </Popover>
    </div>
  );
}
