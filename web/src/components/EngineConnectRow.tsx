import { ExternalLink, Loader2 } from "lucide-react";
import { useT } from "../i18n";
import type { EngineConnection } from "../types";
import { ProviderIcon } from "./ask/engineDisplay";
import { connectStep, useEngineConnections, type ConnectableEngine, type ConnectStep } from "./engineConnect";
import { FieldError, StatusDot } from "./FormBits";
import { Button } from "./ui";

const NAMES: Record<ConnectableEngine, string> = { claude: "Claude Code", codex: "Codex", agy: "Antigravity" };

function NextStep({ engine, step, name, onAct }: {
  engine: EngineConnection; step: ConnectStep; name: string; onAct: (cancel?: boolean) => void;
}) {
  const t = useT().onboarding.connect;
  if (step === "ready") return <><StatusDot ok /><span className="text-xs text-stone-500">{t.ready}</span></>;
  if (step === "busy") {
    return (
      <>
        <Loader2 className="h-3.5 w-3.5 animate-spin text-stone-400" aria-hidden="true" />
        <span className="text-xs text-stone-500">{engine.running === "installing" ? t.downloading : t.signingIn}</span>
        {engine.running === "signing_in" && engine.auth_url && (
          <a
            href={engine.auth_url}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-xs font-medium text-stone-700 underline underline-offset-2 transition hover:text-stone-900"
          >
            <span>{t.openSignInPage}</span>
            <ExternalLink className="h-3 w-3" aria-hidden="true" />
          </a>
        )}
        <Button variant="ghost" size="xs" onClick={() => onAct(true)}>{t.cancel}</Button>
      </>
    );
  }
  const label = step === "download" ? t.download : t.signIn;
  return <Button variant="secondary" size="xs" aria-label={`${name} · ${label}`} onClick={() => onAct()}>{label}</Button>;
}

/** One engine with its next step: download, sign in, or ready. `onSelect` makes an installed one selectable. */
export function EngineConnectRow({ engine, selected = false, onSelect, onAct }: {
  engine: EngineConnection; selected?: boolean; onSelect?: () => void; onAct: (cancel?: boolean) => void;
}) {
  const t = useT().onboarding.connect;
  const step = connectStep(engine);
  const name = NAMES[engine.id];
  const selectable = Boolean(onSelect) && engine.installed;
  return (
    <div className={`rounded-xl border bg-white transition ${selected ? "border-stone-900" : "border-stone-200"}`}>
      <div className="flex items-center gap-2 pr-3">
        <button
          type="button"
          disabled={!selectable}
          aria-pressed={onSelect ? selected : undefined}
          onClick={onSelect}
          className="flex min-w-0 flex-1 items-center gap-2.5 rounded-xl px-3 py-2.5 text-left focus-visible:ring-2 focus-visible:ring-brand/30 disabled:cursor-default"
        >
          <ProviderIcon engine="local_cli" provider={engine.id} size={16} />
          <span className="truncate text-sm font-medium text-stone-800">{name}</span>
          <span className="truncate text-xs text-stone-500">{t.account[engine.id]}</span>
        </button>
        <div className="flex shrink-0 items-center gap-1.5" role="status">
          <NextStep engine={engine} step={step} name={name} onAct={onAct} />
        </div>
      </div>
      {engine.failed && step !== "busy" && (
        <FieldError className="px-3 pb-2.5 break-words" message={t.failed[engine.failed.phase](engine.failed.detail)} />
      )}
    </div>
  );
}

/** Settings: the chosen engine while it is not ready. */
export function EngineConnectNotice({ id, onReady }: { id: ConnectableEngine; onReady: () => void }) {
  const { list, error, act } = useEngineConnections(true, (ready) => { if (ready === id) onReady(); });
  const engine = list.find((c) => c.id === id);
  if (!engine || connectStep(engine) === "ready") return null;
  return (
    <div className="space-y-1.5">
      <EngineConnectRow engine={engine} onAct={(cancel) => void act(id, cancel)} />
      <FieldError message={error} />
    </div>
  );
}
