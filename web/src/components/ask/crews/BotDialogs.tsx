import { useState, type ReactNode } from "react";
import { fetchDomainRepos } from "../../../api";
import { settingsSectionRequest } from "../../../configBus";
import { changeCrew, createCrew } from "../../../crewsApi";
import type { Crew } from "../../../crewTypes";
import { isSingleSpace, useDomains } from "../../../domains";
import { useT } from "../../../i18n";
import { encodeBot, type BotLook } from "../../../logo/botLook";
import type { DomainId, DomainRepo } from "../../../types";
import { cn } from "../../../utils/cn";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import type { ToastFn } from "../../../utils/useTodoActions";
import { FieldError } from "../../FormBits";
import { Button, Dialog, DialogContent, DialogTitle, Input, Select, Skeleton } from "../../ui";
import { freshLook, leadLook, leadLooks, memberLook } from "./crewLooks";
import { NAME_MAX, type CrewRow, type MemberRow } from "./crewRows";
import { LOOK_DIALOG, LookPicker } from "./LookPicker";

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

/** The look and the name of a bot; `children` are its other fields. */
function BotDialog({ title, look, onLook, name, onName, placeholder, submit, ready, onSubmit, onClose, children }: {
  title: string; look: BotLook; onLook: (next: BotLook) => void; name: string; onName: (next: string) => void; placeholder?: string;
  submit: string; ready: boolean; onSubmit: () => Promise<boolean>; onClose: () => void; children?: ReactNode;
}) {
  const t = useT().crews;
  const [busy, setBusy] = useState(false);
  const send = async () => {
    if (!ready || busy) return;
    setBusy(true);
    if (!await onSubmit()) setBusy(false);
  };
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className={cn("max-h-[90vh] overflow-y-auto p-6", LOOK_DIALOG)} aria-label={title}>
        <form onSubmit={(e) => { e.preventDefault(); void send(); }}>
          <DialogTitle className="mb-5 text-base font-semibold text-stone-900">{title}</DialogTitle>
          <LookPicker look={look} onLook={onLook}>
            <Input value={name} maxLength={NAME_MAX} disabled={busy} autoFocus aria-label={t.name} placeholder={placeholder ?? t.name} onChange={(e) => onName(e.target.value)} className="mt-2" />
            {children}
          </LookPicker>
          <div className="mt-5 flex justify-end"><Button type="submit" variant="primary" size="md" disabled={!ready} loading={busy}>{submit}</Button></div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** A lead for a repository, or (`crew`) a member under one. What it is responsible for is said in its chat. */
export function NewBotDialog({ crew, rows, onClose, onLead, onMember, onToast }: {
  crew: CrewRow | null; rows: CrewRow[]; onClose: () => void; onLead: (crew: Crew) => void; onMember: (crew: Crew, memberId: string) => void; onToast: ToastFn;
}) {
  const t = useT().crews, domains = useDomains();
  const [look, setLook] = useState(() => freshLook(crew ? [leadLook(crew.id, crew.logo), ...crew.members.map((m) => memberLook(m.id, m.logo))] : leadLooks(rows), !crew));
  const [name, setName] = useState("");
  const [picked, setPicked] = useState("");
  const { choices, failed } = useRepoChoices();
  const choice = choices?.find((c) => c.key === picked) ?? (choices?.length === 1 ? choices[0] : undefined);

  const create = async () => {
    try {
      const bot = { name: name.trim(), logo: encodeBot(look) };
      if (crew) {
        const res = await changeCrew(crew.id, { members: [bot] });
        onMember(res.crew, res.added[0]!);
      } else {
        // Called like its repository unless it gets a name.
        onLead((await createCrew({ repo: choice!.repo.path, workspace: choice!.workspace, logo: bot.logo, ...(bot.name && { name: bot.name }) })).crew);
      }
      return true;
    } catch (err) {
      onToast(errMsg(err, t.createFailed), { tone: "error" });
      return false;
    }
  };
  const single = isSingleSpace(domains.list);

  return (
    <BotDialog
      title={crew ? t.newMember : t.newLead} look={look} onLook={setLook} name={name} onName={setName} placeholder={crew ? undefined : choice?.repo.name}
      submit={t.create} ready={crew ? Boolean(name.trim()) : Boolean(choice)} onSubmit={create} onClose={onClose}
    >
      {!crew && (
        <div className="min-h-8 w-full">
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
              size="md" value={choice?.key ?? ""} onValueChange={setPicked} placeholder={t.pickRepo} aria-label={t.repo} triggerClassName="w-full"
              options={choices.map((c) => ({ value: c.key, label: c.repo.name, description: single ? undefined : domains.byId[c.workspace]?.label }))}
            />
          )}
        </div>
      )}
    </BotDialog>
  );
}

/** Another look or name for a lead, or for one of its members. */
export function EditBotDialog({ crew, member, onClose, onSaved, onToast }: {
  crew: CrewRow; member: MemberRow | null; onClose: () => void; onSaved: (crew: Crew) => Promise<void>; onToast: ToastFn;
}) {
  const t = useT().crews, bot = member ?? crew;
  const [look, setLook] = useState(() => (member ? memberLook : leadLook)(bot.id, bot.logo));
  const [name, setName] = useState(bot.name);
  const save = async () => {
    const next = { name: name.trim(), logo: encodeBot(look) };
    try {
      await onSaved((await changeCrew(crew.id, member ? { members: [{ id: member.id, ...next }] } : next)).crew);
      return true;
    } catch (err) {
      onToast(errMsg(err, t.saveFailed), { tone: "error" });
      return false;
    }
  };
  return <BotDialog title={t.editOf(bot.name)} look={look} onLook={setLook} name={name} onName={setName} submit={t.save} ready={Boolean(name.trim())} onSubmit={save} onClose={onClose} />;
}
