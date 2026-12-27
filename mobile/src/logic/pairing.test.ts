import assert from "node:assert/strict";
import { test } from "node:test";
import { stringsFor } from "../i18n.ts";
import { isConnectionDrop, LINK_ERROR_CODES, linkErrorCode } from "./linkErrors.ts";

test("linkErrorCode maps all known granular codes and falls back to failed", () => {
  for (const code of LINK_ERROR_CODES) {
    assert.equal(linkErrorCode({ code }), code);
  }
  assert.equal(linkErrorCode({ code: "something_else" }), "failed");
  assert.equal(linkErrorCode(null), "failed");
  assert.equal(linkErrorCode(new Error("boom")), "failed");
});

test("a read is tried again when no connection came about, whatever the reason given", () => {
  assert.deepEqual(LINK_ERROR_CODES.filter((code) => isConnectionDrop({ code })), ["dns_failed", "tls_error", "lan_unreachable", "unreachable"]);
});

test("both zh-CN and en provide distinct actionable pairing messages for key failure modes", () => {
  for (const locale of ["zh-CN", "en"]) {
    const errors = stringsFor(locale).pair.errors;
    for (const code of LINK_ERROR_CODES) {
      assert.equal(typeof errors[code], "string");
      assert.ok(errors[code].trim().length > 0, `${locale}:${code}`);
    }
    const distinct = new Set([
      errors.dns_failed,
      errors.tls_error,
      errors.pin_mismatch,
      errors.forbidden_host,
      errors.forbidden_public,
      errors.edge_blocked,
      errors.remote_off,
      errors.lan_unreachable,
      errors.unreachable,
      errors.timeout,
      errors.pairing_invalid,
    ]);
    assert.equal(distinct.size, 11, `${locale} pairing errors should be distinct`);
  }
});
