import { useCallback, useEffect, useRef, useState } from "react";
import { fetchSessionProposalEvents, sessionProposalStreamUrl } from "../api";
import { tr } from "../i18n";
import type { DomainId } from "../types";
import type { SessionEventRecord, SessionSnapshotData } from "../sessionDetailTypes";
import { errMsg } from "../utils/common";
import { dropRewound } from "./sessionDetailHelpers";

const ACTIVE_STATES = new Set(["running", "working", "in_progress", "executing", "queued", "pending", "waiting", "starting"]);

export function isSessionStateActive(state?: string): boolean {
  return Boolean(state && ACTIVE_STATES.has(state.trim().toLowerCase()));
}

export interface SessionDetailState {
  loading: boolean;
  error: string | null;
  connected: boolean;
  supportsEvents: boolean;
  runnerId: string;
  sessionId: string;
  turnCount: number;
  snapshot: SessionSnapshotData | null;
  events: SessionEventRecord[];
  summary: string | null;
  refresh: () => void;
}

function mergeEvents(prev: SessionEventRecord[], incoming: SessionEventRecord[]): SessionEventRecord[] {
  if (!incoming.length) return prev;
  // O(1) fast path for monotonic SSE frames (99.9% of live updates).
  const lastPrevSeq = prev.length ? prev[prev.length - 1].seq : 0;
  let strictlyIncreasing = incoming[0].seq > lastPrevSeq;
  for (let i = 1; strictlyIncreasing && i < incoming.length; i++) {
    if (incoming[i].seq <= incoming[i - 1].seq) strictlyIncreasing = false;
  }
  if (strictlyIncreasing) {
    return prev.length ? [...prev, ...incoming] : [...incoming];
  }
  const seen = new Set(prev.map((e) => e.seq));
  const next = [...prev];
  for (const ev of incoming) {
    if (!seen.has(ev.seq)) {
      seen.add(ev.seq);
      next.push(ev);
    }
  }
  next.sort((a, b) => a.seq - b.seq);
  return next;
}

export function useSessionDetailStream(domain: DomainId, proposalId: string, open: boolean): SessionDetailState {
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState(false);
  const [supportsEvents, setSupportsEvents] = useState(true);
  const [runnerId, setRunnerId] = useState("");
  const [sessionId, setSessionId] = useState("");
  const [turnCount, setTurnCount] = useState(1);
  const [snapshot, setSnapshot] = useState<SessionSnapshotData | null>(null);
  const [events, setEvents] = useState<SessionEventRecord[]>([]);
  const [summary, setSummary] = useState<string | null>(null);
  const [reloadNonce, setReloadNonce] = useState(0);

  const lastSeqRef = useRef(0);
  const activeRef = useRef(false);
  const isActive = isSessionStateActive(snapshot?.state ?? snapshot?.status);
  activeRef.current = isActive;

  const refresh = useCallback(() => {
    setReloadNonce((n) => n + 1);
  }, []);

  // Reset state when switching to a different proposal.
  useEffect(() => {
    lastSeqRef.current = 0;
    setEvents([]);
    setSnapshot(null);
    setSummary(null);
    setError(null);
  }, [domain, proposalId]);

  // Initial load + live SSE stream (with automatic polling fallback if SSE disconnects while running).
  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    let es: EventSource | null = null;
    let pollTimer: number | null = null;

    const clearLive = () => {
      if (es) { es.close(); es = null; }
      if (pollTimer !== null) { window.clearInterval(pollTimer); pollTimer = null; }
      setConnected(false);
    };

    const startPollingFallback = () => {
      if (cancelled || pollTimer !== null) return;
      pollTimer = window.setInterval(() => {
        if (cancelled || !activeRef.current) { clearLive(); return; }
        void fetchSessionProposalEvents(domain, proposalId, lastSeqRef.current)
          .then((res) => {
            if (cancelled) return;
            setSnapshot(res.snapshot ?? null);
            setTurnCount(res.turn_count || 1);
            if (typeof res.summary === "string") setSummary(res.summary);
            if (res.events?.length) {
              lastSeqRef.current = Math.max(lastSeqRef.current, res.events[res.events.length - 1].seq);
              setEvents((prev) => dropRewound(mergeEvents(prev, res.events)));
            }
            if (!isSessionStateActive(res.snapshot?.state ?? res.snapshot?.status)) {
              clearLive();
            }
          })
          .catch(() => {});
      }, 2000);
    };

    const openStream = () => {
      if (cancelled || typeof EventSource === "undefined") {
        startPollingFallback();
        return;
      }
      const url = sessionProposalStreamUrl(domain, proposalId, lastSeqRef.current);
      es = new EventSource(url);
      es.onopen = () => { if (!cancelled) setConnected(true); };
      es.addEventListener("session_event", (evt) => {
        if (cancelled) return;
        try {
          const rec = JSON.parse((evt as MessageEvent<string>).data) as SessionEventRecord;
          if (typeof rec.seq === "number" && rec.seq > lastSeqRef.current) {
            lastSeqRef.current = rec.seq;
          }
          setEvents((prev) => dropRewound(mergeEvents(prev, [rec])));
          if (rec.kind === "rewind") refresh();
        } catch {
          // Ignore malformed SSE frame.
        }
      });
      es.addEventListener("snapshot", (evt) => {
        if (cancelled) return;
        try {
          const data = JSON.parse((evt as MessageEvent<string>).data) as {
            snapshot?: SessionSnapshotData;
            supports_events?: boolean;
            runner_id?: string;
            session_id?: string;
            turn_count?: number;
          };
          if (data.snapshot) setSnapshot(data.snapshot);
          if (typeof data.supports_events === "boolean") setSupportsEvents(data.supports_events);
          if (data.runner_id) setRunnerId(data.runner_id);
          if (data.session_id) setSessionId(data.session_id);
          if (data.turn_count) setTurnCount(data.turn_count);
        } catch {
          // Ignore malformed frame.
        }
      });
      es.addEventListener("done", () => {
        if (!cancelled) clearLive();
      });
      es.onerror = () => {
        if (cancelled) return;
        if (es) { es.close(); es = null; }
        setConnected(false);
        if (activeRef.current) startPollingFallback();
      };
    };

    setLoading(true);
    setError(null);
    void fetchSessionProposalEvents(domain, proposalId, 0)
      .then((res) => {
        if (cancelled) return;
        setLoading(false);
        setSupportsEvents(Boolean(res.supports_events));
        setRunnerId(res.runner_id || "");
        setSessionId(res.session_id || "");
        setTurnCount(res.turn_count || 1);
        setSnapshot(res.snapshot ?? null);
        if (typeof res.summary === "string") setSummary(res.summary);
        const list = res.events ?? [];
        lastSeqRef.current = list.length ? list[list.length - 1].seq : 0;
        setEvents(dropRewound(list));
        if (isSessionStateActive(res.snapshot?.state ?? res.snapshot?.status)) {
          openStream();
        }
      })
      .catch((err) => {
        if (cancelled) return;
        setLoading(false);
        setError(errMsg(err, tr().verify.card.detail.loadFailed));
      });

    return () => {
      cancelled = true;
      clearLive();
    };
  }, [domain, proposalId, open, reloadNonce, refresh]);

  return { loading, error, connected, supportsEvents, runnerId, sessionId, turnCount, snapshot, events, summary, refresh };
}
