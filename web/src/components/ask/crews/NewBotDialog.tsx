import { useState } from "react";
import { fetchDomainRepos } from "../../../api";
import { settingsSectionRequest } from "../../../configBus";
import { changeCrew, createCrew } from "../../../crewsApi";
import type { Crew } from "../../../crewTypes";
import { isSingleSpace, useDomains } from "../../../domains";
import { useT } from "../../../i18n";
import { encodeLogo, LOGO_PRESETS, PRESET_KEYS, TILE_COLORS, type LogoStyle } from "../../../logo/logoStyle";
import type { DomainId, DomainRepo } from "../../../types";
import { cn } from "../../../utils/cn";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import type { ToastFn } from "../../../utils/useTodoActions";
import { FieldError } from "../../FormBits";
import { Swatches } from "../../settings/LogoEditor";
import { Button, Dialog, DialogContent, DialogTitle, Input, Select, Skeleton } from "../../ui";
import { ZenoLogo } from "../../ZenoLogo";
import { FOCUS } from "../ChildTopicRows";
import { freshLeadLook, freshMemberLook, memberLook } from "./crewLooks";
import { NAME_MAX, type CrewRow } from "./crewRows";

/** What makes a bot: how it looks and what it is called. */
function LookAndName({ look, onLook, name, onName, placeholder, disabled }: {
  look: LogoStyle; onLook: (next: LogoStyle) => void; name: string; onName: (next: string) => void; placeholder: string; disabled: boolean;
}) {
  const tt = useT(), t = tt.crews, tl = tt.settings.general.logo;
  /** A colour that is still being dragged. */
  const [trial, setTrial] = useState<string | null>(null);
  return (
    <>
      <div className="flex justify-center py-5"><ZenoLogo size={96} look={trial ? { ...look, tile: trial } : look} /></div>
      <div role="radiogroup" aria-label={tl.presetsLabel} className="flex justify-between">
        {PRESET_KEYS.map((key) => (
          <button
            key={key} type="button" role="radio" aria-checked={look.line === LOGO_PRESETS[key].line} aria-label={tl.presets[key]} disabled={disabled}
            onClick={() => onLook({ ...LOGO_PRESETS[key], tile: look.tile })}
            className={cn("rounded-xl p-1.5 transition-colors hover:bg-pill", look.line === LOGO_PRESETS[key].line && "bg-pill", FOCUS)}
          >
            <ZenoLogo size={36} look={{ ...LOGO_PRESETS[key], tile: look.tile }} animated={false} trackCursor={false} />
          </button>
        ))}
      </div>
      <div className="mt-4 flex justify-center">
        <Swatches
          label={tl.tile} bare colors={TILE_COLORS} value={look.tile} onPreview={setTrial}
          onPick={(tile) => { setTrial(null); onLook({ ...look, tile }); }}
        />
      </div>
      <Input value={name} maxLength={NAME_MAX} disabled={disabled} autoFocus aria-label={t.name} placeholder={placeholder} onChange={(e) => onName(e.target.value)} className="mt-5" />
    </>
  );
}

interface Choice { key: string; workspace: DomainId; repo: DomainRepo }

/** The registered repositories; null while they are being read. */
function useRepoChoices() {
  const t = useT().crews, domains = useDomains();
  const [choices, setChoices] = useState<Choice[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  usePolling(async (signal) => {
    try {
      const lists = await Promise.all(domains.list.map(async (d) => (await fetchDomainRepos(d.id)).repos
        .filter((r) => r.is_git && r.exists && r.source !== "sources_scan")
        .map((repo): Choice => ({ key: `${d.id}|${repo.path}`, workspace: d.id, repo }))));
      if (!signal.aborted) { setChoices(lists.flat()); setFailed(null); }
    } catch (err) {
      if (!signal.aborted) setFailed(errMsg(err, t.reposFailed));
    }
  }, "once");
  return { choices, failed };
}

/** A lead for a repository, or (`crew`) a member under one. What it is responsible for is said in its chat. */
export function NewBotDialog({ crew, rows, onClose, onLead, onMember, onToast }: {
  crew: CrewRow | null; rows: CrewRow[]; onClose: () => void; onLead: (crew: Crew) => void; onMember: (crew: Crew, memberId: string) => void; onToast: ToastFn;
}) {
  const t = useT().crews, domains = useDomains();
  const [look, setLook] = useState(() => (crew ? freshMemberLook(crew.members.map((m) => memberLook(m.id, m.logo))) : freshLeadLook(rows)));
  const [name, setName] = useState("");
  const [picked, setPicked] = useState("");
  const [busy, setBusy] = useState(false);
  const { choices, failed } = useRepoChoices();
  const choice = choices?.find((c) => c.key === picked) ?? (choices?.length === 1 ? choices[0] : undefined);
  const ready = crew ? Boolean(name.trim()) : Boolean(choice);

  const create = async () => {
    if (!ready || busy) return;
    setBusy(true);
    try {
      const bot = { name: name.trim(), logo: encodeLogo(look) };
      if (crew) {
        const res = await changeCrew(crew.id, { members: [bot] });
        onMember(res.crew, res.added[0]!);
      } else {
        // Called like its repository unless it gets a name.
        onLead((await createCrew({ repo: choice!.repo.path, workspace: choice!.workspace, logo: bot.logo, ...(bot.name && { name: bot.name }) })).crew);
      }
    } catch (err) {
      onToast(errMsg(err, t.createFailed), { tone: "error" });
      setBusy(false);
    }
  };
  const title = crew ? t.newMember : t.newLead, single = isSingleSpace(domains.list);

  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="max-h-[90vh] max-w-sm overflow-y-auto p-5" aria-label={title}>
        <form onSubmit={(e) => { e.preventDefault(); void create(); }}>
          <DialogTitle className="text-base font-semibold text-stone-900">{title}</DialogTitle>
          <LookAndName look={look} onLook={setLook} name={name} onName={setName} placeholder={choice && !crew ? choice.repo.name : t.name} disabled={busy} />
          {!crew && (
            <div className="mt-2.5 min-h-8">
              {choices === null && !failed && <Skeleton className="h-8 w-full" />}
              <FieldError message={failed} />
              {choices?.length === 0 && (
                <p className="flex items-center justify-between gap-2 text-sm text-stone-600">
                  {t.noRepos}
                  <Button variant="secondary" size="sm" onClick={() => { onClose(); settingsSectionRequest.emit("sources"); }}>{t.openSources}</Button>
                </p>
              )}
              {!!choices?.length && (
                <Select
                  size="md" value={choice?.key ?? ""} onValueChange={setPicked} placeholder={t.pickRepo} aria-label={t.repo} triggerClassName="w-full" disabled={busy}
                  options={choices.map((c) => ({ value: c.key, label: c.repo.name, description: single ? undefined : domains.byId[c.workspace]?.label }))}
                />
              )}
            </div>
          )}
          <div className="mt-5 flex justify-end"><Button type="submit" variant="primary" size="md" disabled={!ready} loading={busy}>{t.create}</Button></div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
