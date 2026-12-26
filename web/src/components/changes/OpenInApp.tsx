import { useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { openChangedRepo } from "../../api";
import { useT } from "../../i18n";
import type { ChangesApp } from "../../types";
import { errMsg, readJsonStorage, writeJsonStorage } from "../../utils/common";
import type { SessionScope } from "../../utils/sessionScope";
import type { ToastFn } from "../../utils/useTodoActions";
import { Button, Popover, PopoverContent, PopoverTrigger } from "../ui";
import { pickApp } from "./codeChanges";

const LAST_APP_KEY = "zeno.changes.openApp";

/** Opens the folder of a repository in the app used last, or in another one from the menu. */
export function OpenInApp({ scope, repo, apps, onToast }: { scope: SessionScope; repo: string; apps: ChangesApp[]; onToast?: ToastFn }) {
  const t = useT().changes;
  const [menuOpen, setMenuOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const app = pickApp(apps, readJsonStorage<string>(LAST_APP_KEY, ""));
  if (!app) return null;

  const openIn = async (next: ChangesApp) => {
    writeJsonStorage(LAST_APP_KEY, next.id);
    setMenuOpen(false);
    setBusy(true);
    try {
      await openChangedRepo(scope, repo, next.id);
    } catch (err) {
      onToast?.(errMsg(err, t.openFailed), { tone: "error" });
    } finally {
      setBusy(false);
    }
  };

  const more = apps.length > 1;
  return (
    <div className="flex shrink-0">
      <Button variant="secondary" size="xs" disabled={busy} onClick={() => void openIn(app)} className={more ? "rounded-r-none" : undefined}>
        {app.kind === "folder" ? t.showFolder(app.name) : t.openWith(app.name)}
      </Button>
      {more && (
        <Popover open={menuOpen} onOpenChange={setMenuOpen}>
          <PopoverTrigger asChild>
            <Button variant="secondary" size="xs" disabled={busy} aria-label={t.chooseApp} className="-ml-px rounded-l-none px-1.5">
              <ChevronDown className="h-3 w-3" aria-hidden="true" />
            </Button>
          </PopoverTrigger>
          <PopoverContent className="min-w-44 p-1">
            <div role="menu" aria-label={t.chooseApp}>
              {apps.map((a) => (
                <button
                  key={a.id} type="button" role="menuitem" onClick={() => void openIn(a)}
                  className="flex w-full items-center justify-between gap-3 rounded-lg px-2.5 py-1.5 text-left text-xs text-stone-700 transition hover:bg-pill hover:text-stone-900 focus-visible:ring-2 focus-visible:ring-brand/25"
                >
                  {a.kind === "folder" ? t.folderApp(a.name) : a.name}
                  {a.id === app.id && <Check className="h-3.5 w-3.5 text-brand" aria-hidden="true" />}
                </button>
              ))}
            </div>
          </PopoverContent>
        </Popover>
      )}
    </div>
  );
}
