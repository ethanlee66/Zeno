import { useState, type ReactNode } from "react";
import native from "../../../modules/zeno-link/src/ZenoLink";
import { retryDispatch, stopDispatch } from "../../api";
import { useMounted } from "../../hooks";
import { t } from "../../i18n";
import { retryOf, waitingOf, type Child, type ChildPage } from "../../logic/children.ts";
import type { Nav } from "../../nav";
import { useTopicTitle } from "../../topics";
import { Link, Note, Press, Txt, styles } from "../../ui";

/** Back to the chat a child topic came from. */
export function SourceLink({ child, nav }: { child: Child; nav: Nav }): ReactNode {
  const title = useTopicTitle(child.parent);
  if (!child.parent) return null;
  return (
    <Press onPress={() => nav.push({ kind: "chat", id: child.parent })} slop={10} style={styles.shrink}>
      <Txt size="small" tone="brandInk" lines={1}>
        {t.chat.from(title || t.chat.topics)}
      </Txt>
    </Press>
  );
}

/** Zeno's instruction that still waits for its turn, or that did not work out and can be given once more. */
export function ChildNote({
  page,
  canSend,
  running,
  full,
  onDone,
}: {
  page: ChildPage;
  canSend: boolean;
  running: boolean;
  /** The instruction itself stands on the page already. */
  full?: boolean;
  onDone: () => Promise<unknown>;
}): ReactNode {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState("");
  const mounted = useMounted();
  const waiting = waitingOf(page);
  const again = waiting || running ? null : retryOf(page);
  const about = waiting ?? again;
  if (!about) return null;
  const act = async () => {
    if (busy) return;
    native.haptic("tick");
    setBusy(true);
    setFailed("");
    const ok = await (waiting ? stopDispatch : retryDispatch)(about.id);
    await onDone();
    if (!mounted.current) return;
    setBusy(false);
    if (!ok) setFailed(waiting ? t.chat.notice.stopFailed : t.chat.retryFailed);
  };
  const busyLabel = waiting ? t.chat.stopping : t.common.starting;
  const label = waiting ? t.chat.stop : t.common.retry;
  const isStopped = about.state === "stopped";
  const head = waiting ? t.chat.child.queued : isStopped ? t.chat.child.stopped : t.chat.child.failed;
  return (
    <Note
      tone={waiting || isStopped ? "plain" : "danger"}
      action={canSend && <Link label={busy ? busyLabel : label} onPress={() => void act()} />}
    >
      {[head, about.reason, waiting && !full && about.message, failed].filter(Boolean).join("\n")}
    </Note>
  );
}
