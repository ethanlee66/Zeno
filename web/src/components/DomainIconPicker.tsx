import { useState } from "react";
import { RotateCcw } from "lucide-react";
import { useT } from "../i18n";
import type { DomainInfo } from "../types";
import {
  DOMAIN_ICONS, resolveDomainIcon, useDomainIconPrefs, type DomainIconId, type DomainIconTone,
} from "../utils/domainIcons";
import { SpaceIconBadge } from "./SidebarParts";
import { Popover, PopoverContent, PopoverTrigger, SegmentedControl, Tooltip } from "./ui";

export interface DomainIconPickerProps {
  domain: DomainInfo;
  index: number;
}

export function DomainIconPicker({ domain, index }: DomainIconPickerProps) {
  const ts = useT().shell.sidebar;
  const { icons, tone, setDomainIcon, setTone } = useDomainIconPrefs();
  const [open, setOpen] = useState(false);
  const { id: activeIconId, isCustom } = resolveDomainIcon(domain, index, icons);

  const pick = (iconId: DomainIconId) => {
    setDomainIcon(domain.id, iconId);
    setOpen(false);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <Tooltip content={ts.editIconTip} side="top" disabled={open}>
        <PopoverTrigger asChild>
          <button
            type="button"
            aria-label={`${domain.label} · ${ts.editIconTip}`}
            onClick={(e) => e.stopPropagation()}
            className="flex shrink-0 items-center justify-center rounded-[7px] p-0.5 transition hover:ring-1 hover:ring-border-strong focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-brand/30"
          >
            <SpaceIconBadge domain={domain} index={index} />
          </button>
        </PopoverTrigger>
      </Tooltip>

      <PopoverContent side="right" align="start" sideOffset={10} className="w-[260px] space-y-3 p-3">
        <div className="flex items-center justify-between gap-2">
          <span className="truncate text-xs font-semibold text-stone-900">
            {ts.iconPickerTitle(domain.label)}
          </span>
          {isCustom && (
            <button
              type="button"
              onClick={() => setDomainIcon(domain.id, null)}
              className="inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 text-xs text-stone-500 transition hover:bg-pill hover:text-stone-900"
            >
              <RotateCcw className="h-3 w-3" aria-hidden="true" />
              <span>{ts.iconReset}</span>
            </button>
          )}
        </div>

        <SegmentedControl<DomainIconTone>
          size="sm"
          value={tone}
          onChange={setTone}
          options={[
            { value: "tinted", label: ts.iconToneTinted },
            { value: "mono", label: ts.iconToneMono },
          ]}
        />

        <div className="grid grid-cols-6 gap-1" role="group" aria-label={ts.iconPickerTitle(domain.label)}>
          {DOMAIN_ICONS.map(({ id, Icon }) => {
            const selected = id === activeIconId;
            const name = ts.iconNames[id];
            return (
              <Tooltip key={id} content={name} side="top">
                <button
                  type="button"
                  aria-label={name}
                  aria-pressed={selected}
                  onClick={() => pick(id)}
                  className={`flex size-9 items-center justify-center rounded-lg transition-colors duration-100 ${
                    selected
                      ? "bg-brand-tint text-brand-ink ring-1 ring-inset ring-brand-border"
                      : "text-stone-600 hover:bg-pill hover:text-stone-900"
                  }`}
                >
                  <Icon className="h-4 w-4 stroke-[1.85]" aria-hidden="true" />
                </button>
              </Tooltip>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}
