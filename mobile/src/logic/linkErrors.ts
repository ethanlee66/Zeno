import type { LinkErrorCode } from "../../modules/zeno-link/src/ZenoLink.ts";
import { obj } from "./model.ts";

export const LINK_ERROR_CODES: readonly LinkErrorCode[] = [
  "bad_code",
  "pairing_invalid",
  "rate_limited",
  "dns_failed",
  "tls_error",
  "pin_mismatch",
  "forbidden_host",
  "forbidden_public",
  "edge_blocked",
  "forbidden",
  "remote_off",
  "lan_unreachable",
  "unreachable",
  "timeout",
  "not_paired",
  "failed",
];

export const linkErrorCode = (e: unknown): LinkErrorCode =>
  LINK_ERROR_CODES.find((c) => c === obj(e).code) ?? "failed";

/** No connection came about. Switching networks can also look like a missing name or a cut handshake. */
export const isConnectionDrop = (e: unknown): boolean =>
  ["unreachable", "lan_unreachable", "dns_failed", "tls_error"].includes(linkErrorCode(e));
