import { useRef } from "react";
import { ExternalLink, X } from "lucide-react";
import { useT } from "../../i18n";
import { Button, Dialog, DialogContent, DialogTitle, Tooltip } from "../ui";
import { LightboxImage } from "./AskComposerParts";

/** A picture of the chat in full size. */
export function ImageLightbox({ image, onClose }: { image: { url: string; name: string } | null; onClose: () => void }) {
  const tt = useT(), t = tt.ask;
  // Still shown while the dialog fades out.
  const lastRef = useRef(image);
  if (image) lastRef.current = image;
  const shown = lastRef.current;
  return (
    <Dialog open={image !== null} onOpenChange={(open) => { if (!open) onClose(); }}>
      {shown && (
        <DialogContent aria-label={shown.name} className="flex max-h-[92vh] w-auto max-w-[min(92vw,1200px)] flex-col bg-white p-0">
          <div className="flex items-center gap-2 border-b border-stone-200/80 px-4 py-2.5">
            <DialogTitle className="min-w-0 flex-1 truncate text-base font-semibold text-stone-900">{shown.name}</DialogTitle>
            <Tooltip content={t.image.openOriginal}>
              <a href={shown.url} target="_blank" rel="noreferrer" aria-label={t.image.openOriginal} className="inline-flex size-7 items-center justify-center rounded-md text-stone-500 transition hover:bg-stone-100 hover:text-stone-900">
                <ExternalLink className="h-4 w-4" />
              </a>
            </Tooltip>
            <Button variant="ghost" size="icon-sm" onClick={onClose} aria-label={tt.common.close}><X className="h-4 w-4" /></Button>
          </div>
          <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-stone-50 p-3">
            <LightboxImage url={shown.url} name={shown.name} />
          </div>
        </DialogContent>
      )}
    </Dialog>
  );
}
