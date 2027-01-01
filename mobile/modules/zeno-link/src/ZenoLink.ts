import { requireNativeModule, type EventSubscription } from "expo";

/** The phone's link to one Zeno computer. The device token stays in native code: nothing here ever returns it. */

/** Pages that can take the whole unfolded screen: conversations and to-dos. */
export type SpreadPage = "talk" | "todo";
export type Scope = "read" | "operate" | "approve";

/**
 * `off`: not paired. `connecting`: never connected since the last start. `online`: the event stream is open.
 * `offline`: it broke and is being retried. `revoked`: the computer refused the token, pair again.
 */
export type Connection = "off" | "connecting" | "online" | "offline" | "revoked";

export interface LinkState {
  connection: Connection;
  /** Epoch ms when `connection` last changed. */
  since: number;
  /** The computer's host name, e.g. `my-computer.example.ts.net` or `192.168.1.23`. */
  host: string | null;
  deviceName: string | null;
  scopes: Scope[];
  /** How the phone reaches the computer: straight in the same Wi-Fi, over the private network, or over a public address. `null` before the first connection. */
  channel: "lan" | "remote" | "tunnel" | null;
  /** The key of the computer in the LAN, as shown there; `null` when it was paired without one. */
  lanFingerprint: string | null;
  /** Something answered in the LAN with another key, e.g. after the certificate was reset. */
  pinMismatch: boolean;
}

/** An attention event (design remote-access.md §6): what needs the owner, by type and id only. */
export interface Attention {
  type:
    | "session_finished"
    | "reminder_due"
    | "chat_permission"
    /** Zeno answered in a chat; `refId` and `sessionId` are both the chat's session id. */
    | "chat_reply"
    | "resolved";
  domain: string;
  refId: string;
  sessionId: string | null;
}

/** One line of the local delivery record, for judging background delivery. No titles or text. */
export interface Delivery {
  seq: number;
  type: Attention["type"];
  /** Epoch ms: recorded on the computer / handled on the phone. */
  sentAt: number;
  receivedAt: number;
  /** `live`: over the open stream. `catchup`: missed while disconnected, replayed after. */
  via: "live" | "catchup";
}

export interface Health {
  notificationsAllowed: boolean;
  /** Exempt from battery optimization, so the connection may stay open while the phone sleeps. */
  batteryUnrestricted: boolean;
  serviceRunning: boolean;
  /** Epoch ms of the last periodic check, null when none ran yet. */
  lastCheckAt: number | null;
}

export interface HttpResult {
  status: number;
  body: string;
}

/** What happens to a stream opened with `openStream`, in order. The last one is `end`, exactly once unless JS closed it. */
export type StreamEvent =
  | { id: string; kind: "open" }
  /**
   * One server-sent event; `data` is its JSON text. `delta` events that arrive within about 40 ms come as one, with
   * the texts joined (`{"text": …}`) and the last `seq`. `seq` is null for events outside the numbered log.
   */
  | { id: string; kind: "frame"; event: string; data: string; seq: number | null }
  /**
   * `closed`: over after `open`, by the server or a broken connection; the last frame tells whether the turn is complete.
   * `refused`: another answer than an event stream (`status`, and `body` up to 64 KB, null if larger). Without a
   * status it was not sent: not paired, a path or send id that is not allowed.
   * `unreachable`, `timeout`: nothing was received, but the computer may have got the request.
   */
  | {
      id: string;
      kind: "end";
      reason: "closed" | "refused" | "unreachable" | "timeout";
      status: number | null;
      body: string | null;
    };

/** `step`: one more position passed. `edge`: letting go now does something. `hold`: a long press took hold. */
export type Haptic = "tick" | "success" | "failure" | "step" | "edge" | "hold";

/** The phone's back gesture while the finger is down. `commit`: let go, the press follows. `progress`: 0 to 1. */
export interface BackEvent {
  phase: "start" | "move" | "cancel" | "commit";
  progress: number;
}

/** `code` of a rejected `pair`, `request`, `upload` or one of the file functions. */
export type LinkErrorCode =
  | "bad_code"
  | "pairing_invalid"
  | "rate_limited"
  | "dns_failed"
  | "tls_error"
  | "pin_mismatch"
  | "forbidden_host"
  | "forbidden_public"
  | "edge_blocked"
  | "forbidden"
  | "remote_off"
  | "lan_unreachable"
  | "unreachable"
  | "timeout"
  | "not_paired"
  | "failed";

interface NativeLink {
  pair(uri: string, deviceName: string): Promise<LinkState>;
  unpair(): Promise<void>;
  getState(): LinkState;
  reconnect(): void;
  /** `sendId` (8 to 64 letters, digits, `_`, `-`) goes out as `X-Zeno-Send-Id`. */
  request(
    method: "GET" | "POST",
    path: string,
    body: string | null,
    timeoutMs: number,
    sendId?: string | null,
  ): Promise<HttpResult>;
  /** POSTs a JSON body and reports the event stream it answers with as `stream` events. Throws only when `id` is in use. */
  openStream(id: string, path: string, body: string, sendId: string | null): void;
  /**
   * Safe to repeat. An event that was already on its way to JS can still arrive: use a new id for every stream and
   * ignore those you closed.
   */
  closeStream(id: string): void;
  /**
   * POSTs a `content://` or `file://` file of at most 25 MB to `/api/chat/attachments/<session>?name=…`. Rejects with
   * `failed` when it is larger or cannot be read.
   */
  upload(path: string, fileUri: string, timeoutMs: number): Promise<HttpResult>;
  /**
   * Fetches `/api/chat/attachments/<session>/<id>` or `/api/deliverables/<domain>/<card>/<index>` (always anew, it can
   * change) of at most 25 MB into the private cache and returns its `file://` address. The file can go when newer ones
   * need the space, so ask again instead of keeping the address. Any status but 200 is `failed`.
   */
  fetchFile(path: string, timeoutMs: number): Promise<string>;
  /** Opens a file from `fetchFile` in the phone's app for it. False when there is none. `name` tells the type. */
  openFile(fileUri: string, name: string): Promise<boolean>;
  /** The share sheet for a file from `fetchFile`. */
  shareFile(fileUri: string, name: string): Promise<boolean>;
  /** A JPEG copy of a `content://` or `file://` picture, its longer side at most `maxEdge` pixels. */
  shrinkImage(fileUri: string, maxEdge: number): Promise<{ uri: string; size: number }>;
  /** The chat (session id) or started task (card id) on screen, null for none: no `chat_reply` or `session_finished`
   *  notification for it while the app is in front. */
  setVisible(refId: string | null): void;
  getDeliveries(): Promise<Delivery[]>;
  clearDeliveries(): Promise<void>;
  getHealth(): Health;
  requestNotifications(): Promise<boolean>;
  openBatterySettings(): void;
  openAutostartSettings(): void;
  takeOpenedAttention(): Attention | null;
  /** The computer's logo as last seen, null before the first connection. */
  getLogo(): string | null;
  rememberLogo(logo: string): void;
  /** Whether these pages take the whole unfolded screen. */
  getSpread(page: SpreadPage): boolean;
  rememberSpread(page: SpreadPage, spread: boolean): void;
  /** After how long away the app locks (`LockAfter`), null until the owner chose. */
  getLockAfter(): string | null;
  rememberLockAfter(after: string): void;
  /** When the unlocked app was last left, null while it is locked. Outlives the app being closed. */
  getHiddenAt(): number | null;
  rememberHiddenAt(at: number | null): void;
  /** To-do handoffs dismissed back to the regular list: stores only `domain:id -> taskId:finishedAt`, never content. */
  getDismissedHandoffs(): Record<string, string>;
  rememberDismissedHandoffs(entries: Record<string, string>): void;
  /** Home items pinned locally on this phone: stores only `itemKey -> pinnedAtMs`, never content. */
  getPinnedItems(): Record<string, string>;
  rememberPinnedItems(entries: Record<string, string>): void;
  haptic(kind: Haptic): void;
  /** Reports the phone's back gesture as `back` events while it is on. The press itself still arrives as usual. */
  followBack(on: boolean): void;
  copyText(text: string): void;
  addListener(event: "state", cb: (state: LinkState) => void): EventSubscription;
  addListener(event: "attention", cb: (attention: Attention) => void): EventSubscription;
  addListener(event: "reset", cb: (nothing: object) => void): EventSubscription;
  addListener(event: "opened", cb: (nothing: object) => void): EventSubscription;
  addListener(event: "stream", cb: (event: StreamEvent) => void): EventSubscription;
  addListener(event: "back", cb: (event: BackEvent) => void): EventSubscription;
}

const native = requireNativeModule<NativeLink>("ZenoLink");

export default native;
