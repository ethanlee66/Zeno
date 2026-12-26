import { Component, lazy, Suspense, type ComponentType, type ReactNode } from "react";
import { useT } from "../i18n";
import { Button } from "./ui";

const loaders: Array<() => Promise<unknown>> = [];

/** `React.lazy` for a named export; {@link preloadParts} fetches it ahead of its first use. */
export function lazyPart<K extends string, C extends ComponentType<any>>(load: () => Promise<Record<K, C>>, name: K) {
  loaders.push(load);
  return lazy(() => load().then((m) => ({ default: m[name] })));
}

/** Fetches every part once the page is idle, so opening one later neither waits nor depends on the server then. */
export function preloadParts(): void {
  window.requestIdleCallback?.(() => { for (const load of loaders) load().catch(() => { /* LazyPart shows it when opened */ }); }, { timeout: 5000 });
}

function PartFailed() {
  const t = useT().shell;
  return (
    <div role="alert" className="fixed inset-x-4 bottom-6 z-50 mx-auto flex w-fit max-w-full items-center gap-3 rounded-xl border border-stone-200 bg-white px-4 py-2.5 text-sm text-stone-700 shadow-lg">
      <span>{t.partFailed}</span>
      <Button size="sm" onClick={() => window.location.reload()}>{t.reloadPage}</Button>
    </div>
  );
}

class PartBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? <PartFailed /> : this.props.children; }
}

/** Place for a {@link lazyPart}: when it cannot be loaded (server restarting, files replaced by an update) only this part is missing. */
export const LazyPart = ({ children }: { children: ReactNode }) => <PartBoundary><Suspense fallback={null}>{children}</Suspense></PartBoundary>;
