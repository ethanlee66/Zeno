import { ImageOff } from "lucide-react";
import { useT } from "../i18n";
import { cn } from "../utils/cn";

/** Placeholder for a stored image that is gone (main-session images are swept after 30 days unless still in the window). */
export function ExpiredImage({ className }: { className?: string }) {
  const text = useT().ask.image.expired;
  return (
    <div role="img" aria-label={text} className={cn("flex flex-col items-center justify-center gap-1 rounded-xl border border-dashed border-border-subtle bg-pill px-1 text-center text-xs leading-tight text-ink-muted", className)}>
      <ImageOff className="h-3.5 w-3.5" />{text}
    </div>
  );
}
