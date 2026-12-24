export type ToastTone = "default" | "success" | "warning" | "error";

export interface ToastAction {
  label: string;
  run: () => void;
}

export interface ToastOptions {
  tone?: ToastTone;
  action?: ToastAction;
}

export type ToastFn = (msg: string, opts?: ToastOptions) => void;
