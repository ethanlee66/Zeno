import { useCallback, useRef, useState } from "react";
import { AlertDialog } from "radix-ui";
import { TriangleAlert } from "lucide-react";
import { useT } from "../../i18n";
import { Button } from "./Button";

export interface ConfirmOptions {
  title: string; description?: string; confirmText?: string; cancelText?: string; tone?: "default" | "danger";
}
export interface ConfirmDialogProps extends ConfirmOptions { open: boolean; onConfirm: () => void; onCancel: () => void; }

export function ConfirmDialog({ open, title, description, confirmText, cancelText, tone = "default", onConfirm, onCancel }: ConfirmDialogProps) {
  const t = useT();
  return (
    <AlertDialog.Root open={open} onOpenChange={(next) => !next && onCancel()}>
      <AlertDialog.Portal>
        <AlertDialog.Overlay className="zeno-animate-fade fixed inset-0 z-[80] bg-stone-900/35 backdrop-blur-xs" />
        <AlertDialog.Content className="zeno-animate-zoom fixed top-1/2 left-1/2 z-[80] w-[calc(100vw-2rem)] max-w-md -translate-x-1/2 -translate-y-1/2 rounded-2xl border border-stone-200 bg-white p-5 shadow-2xl outline-none">
          <div className="flex items-start gap-3">
            {tone === "danger" && (
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-rose-50 text-rose-600"><TriangleAlert className="h-4 w-4" /></div>
            )}
            <div className="min-w-0 flex-1">
              <AlertDialog.Title className="text-base font-semibold text-stone-900">{title}</AlertDialog.Title>
              {description && <AlertDialog.Description className="mt-1.5 whitespace-pre-line text-sm leading-relaxed text-stone-600">{description}</AlertDialog.Description>}
            </div>
          </div>
          <div className="mt-5 flex items-center justify-end gap-2">
            <AlertDialog.Cancel asChild><Button variant="secondary" size="md" onClick={onCancel}>{cancelText ?? t.common.cancel}</Button></AlertDialog.Cancel>
            <AlertDialog.Action asChild><Button variant={tone === "danger" ? "danger" : "primary"} size="md" onClick={onConfirm}>{confirmText ?? t.common.ok}</Button></AlertDialog.Action>
          </div>
        </AlertDialog.Content>
      </AlertDialog.Portal>
    </AlertDialog.Root>
  );
}

export function useConfirm() {
  const [state, setState] = useState<{ open: boolean; opts: ConfirmOptions } | null>(null);
  const resolverRef = useRef<((ok: boolean) => void) | null>(null);

  const confirm = useCallback((options: ConfirmOptions): Promise<boolean> => {
    resolverRef.current?.(false);
    setState({ open: true, opts: options });
    return new Promise<boolean>((resolve) => { resolverRef.current = resolve; });
  }, []);

  const settle = useCallback((ok: boolean) => {
    const fn = resolverRef.current;
    resolverRef.current = null;
    setState((prev) => (prev ? { ...prev, open: false } : null));
    fn?.(ok);
  }, []);

  const dialog = state ? <ConfirmDialog open={state.open} {...state.opts} onConfirm={() => settle(true)} onCancel={() => settle(false)} /> : null;
  return { confirm, dialog };
}
