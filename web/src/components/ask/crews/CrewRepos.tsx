import { useState } from "react";
import { X } from "lucide-react";
import { fetchDomainRepos } from "../../../api";
import type { Crew } from "../../../crewTypes";
import { useT } from "../../../i18n";
import type { DomainRepo } from "../../../types";
import { errMsg } from "../../../utils/common";
import { usePolling } from "../../../utils/usePolling";
import { FieldError } from "../../FormBits";
import { Button, Select, Tooltip } from "../../ui";
import { addableRepos, repoName } from "./crewRows";

/** The repositories of a crew; the first one stays. */
export function CrewRepos({ crew, onChange }: { crew: Crew; onChange: (others: string[]) => void }) {
  const t = useT().crews;
  const [repos, setRepos] = useState<DomainRepo[]>([]);
  const [failed, setFailed] = useState<string | null>(null);
  usePolling(async (signal) => {
    try {
      const found = (await fetchDomainRepos(crew.workspace)).repos;
      if (!signal.aborted) { setRepos(found); setFailed(null); }
    } catch (err) {
      if (!signal.aborted) setFailed(errMsg(err, t.reposFailed));
    }
  }, "once", crew.workspace);
  const others = crew.other_repos ?? [], more = addableRepos(crew, repos);
  return (
    <>
      <p className="truncate pt-1.5 text-sm text-ink" title={crew.repo}>{repoName(crew.repo)}</p>
      {others.length > 0 && (
        <ul className="mt-1">
          {others.map((path) => (
            <li key={path} className="flex items-center gap-1">
              <span className="min-w-0 flex-1 truncate py-1 text-sm text-ink" title={path}>{repoName(path)}</span>
              <Tooltip content={t.removeRepo(repoName(path))}>
                <Button variant="danger-ghost" size="icon-xs" aria-label={t.removeRepo(repoName(path))} onClick={() => onChange(others.filter((p) => p !== path))}>
                  <X className="h-3.5 w-3.5" aria-hidden="true" />
                </Button>
              </Tooltip>
            </li>
          ))}
        </ul>
      )}
      <FieldError message={failed} className="mt-1" />
      {more.length > 0 && (
        <Select
          value="" onValueChange={(path) => onChange([...others, path])} placeholder={t.addRepo} aria-label={t.addRepo} triggerClassName="mt-2"
          options={more.map((r) => ({ value: r.path, label: repoName(r.path) }))}
        />
      )}
    </>
  );
}
