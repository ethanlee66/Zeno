import { DOM_CLS, domStyle, useDomains } from "../domains";
import { formatNumber } from "../i18n/format";
import { cn } from "../utils/cn";

export function formatSize(bytes: number): string {
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${formatNumber(mb / 1024, { maximumFractionDigits: 1 })} GB`;
  return `${formatNumber(mb, { maximumFractionDigits: mb >= 10 ? 0 : 1 })} MB`;
}

/** `/Users/<name>/…` or `C:\Users\<name>\…` → `~/…`; keeps the last few segments readable. */
export const shortPath = (p: string) => p.replace(/^\/(Users|home)\/[^/]+/, "~").replace(/^[A-Za-z]:\\Users\\[^\\]+/i, "~");
export const baseName = (p: string) => p.split(/[/\\]/).filter(Boolean).pop() ?? p;

export const DomainChip = ({ domain }: { domain: string }) => {
  const domains = useDomains();
  return (
    <span className={cn("inline-flex shrink-0 items-center rounded-md px-1.5 py-0.5 text-2xs font-medium", DOM_CLS.chip)} style={domStyle(domains.colorOf(domain))}>
      {domains.shortOf(domain)}
    </span>
  );
};
