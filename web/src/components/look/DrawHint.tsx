import { Pencil } from "lucide-react";
import { useT } from "../../i18n";

/** Stands below a drawing board. */
export const DrawHint = () => (
  <p className="inline-flex items-center gap-1.5 text-xs text-stone-500"><Pencil className="h-3 w-3" aria-hidden="true" />{useT().settings.general.logo.drawHint}</p>
);
