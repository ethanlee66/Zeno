import type { ReactNode } from "react";
import { Plus } from "lucide-react";
import { DOM_CLS, domStyle } from "../../domains";
import { useT } from "../../i18n";
import type { DomainConfig } from "../../types";
import { Button, Tooltip } from "../ui";
import type { ConfigScope } from "./model";

// Workspace tabs of the Sources page: the tab bar and the parts of one workspace's tab. The page renders the shared
// Obsidian card between WorkspaceTabBody and WorkspaceRepos (RepoParts), so that card stays mounted when the tab changes.

/** Ref of the active tab: scrolls the bar sideways (only) when the tab was picked from elsewhere on the page. */
function keepTabVisible(el: HTMLElement | null) {
  const bar = el?.parentElement?.parentElement;
  if (!el || !bar) return;
  if (el.offsetLeft < bar.scrollLeft || el.offsetLeft + el.offsetWidth > bar.scrollLeft + bar.clientWidth) bar.scrollLeft = Math.max(0, el.offsetLeft - 24);
}

export function WorkspaceTabBar({ domains, scope, dirty, onSelect, onAdd, addDisabled }: {
  domains: DomainConfig[]; scope: ConfigScope; dirty: Set<ConfigScope>; onSelect: (s: ConfigScope) => void; onAdd: () => void; addDisabled: boolean;
}) {
  const t = useT(), tw = t.settings.workspaces;
  const tabs: Array<{ id: ConfigScope; label: string; color?: string }> = [{ id: "all", label: tw.tabs.all }, ...domains.map((d) => ({ id: d.id, label: d.label || d.id, color: d.color }))];
  return (
    <div data-workspace-tabs className="relative flex w-full min-w-0 items-center overflow-x-auto border-b border-stone-200/80">
      <div role="tablist" aria-label={tw.tabs.aria} className="flex shrink-0 items-center gap-1">
        {tabs.map((tb) => {
          const active = scope === tb.id;
          return (
            <button
              key={tb.id} type="button" role="tab" aria-selected={active} data-workspace-tab={tb.id} ref={active ? keepTabVisible : undefined}
              onClick={() => onSelect(tb.id)} style={tb.color ? domStyle(tb.color) : undefined}
              className={`relative inline-flex shrink-0 cursor-pointer items-center gap-1.5 px-3 py-2 text-xs font-medium transition ${active ? "text-stone-900" : "text-stone-500 hover:text-stone-800"}`}
            >
              {tb.color && <span className={`h-2 w-2 shrink-0 rounded-full ${DOM_CLS.dot}`} aria-hidden="true" />}
              <span className="max-w-40 truncate" title={tb.label}>{tb.label}</span>
              {dirty.has(tb.id) && <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-amber-500" role="img" aria-label={t.common.unsavedDraft} />}
              {active && <span className="absolute right-1.5 bottom-0 left-1.5 h-0.5 rounded-full bg-stone-900" />}
            </button>
          );
        })}
      </div>
      <Tooltip content={tw.create}><Button variant="ghost" size="icon-xs" className="ml-1 shrink-0" disabled={addDisabled} onClick={onAdd} aria-label={tw.create}><Plus className="h-3.5 w-3.5" /></Button></Tooltip>
    </div>
  );
}

export function TabSection({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="space-y-2.5">
      <div className="flex min-h-7 flex-wrap items-center justify-between gap-2">
        <h3 className="text-xs font-medium text-stone-500">{title}</h3>
        {action}
      </div>
      {children}
    </section>
  );
}

/** Upper part of a workspace's tab (inside the page's fieldset): header card, its connections, its WeChat rules. */
export function WorkspaceTabBody({ header, addMenu, connections, wechatOn, routingEditor }: {
  header: ReactNode; addMenu: ReactNode; connections: ReactNode; wechatOn: boolean; routingEditor: ReactNode;
}) {
  const tt = useT().settings.workspaces.tab;
  return (
    <>
      {header}
      <TabSection title={tt.sources} action={addMenu}>{connections}</TabSection>
      <TabSection title={tt.routing}>
        {!wechatOn && <p className="text-xs text-stone-500">{tt.wechatOff}</p>}
        {routingEditor}
      </TabSection>
    </>
  );
}
