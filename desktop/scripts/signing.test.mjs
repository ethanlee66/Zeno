import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { pickSigningIdentity, resolveSigningIdentity } from "./signing.mjs";

const OUT = `  1) ${"A".repeat(40)} "Apple Development: Demo User (TEAMAAAAAA)"
  2) ${"B".repeat(40)} "Developer ID Application: Demo Co (TEAMBBBBBB)"
     2 valid identities found
`;

describe("macOS signing identity", () => {
  it("prefers Developer ID, then Apple Development, then the first identity", () => {
    assert.equal(pickSigningIdentity(OUT), "Developer ID Application: Demo Co (TEAMBBBBBB)");
    assert.equal(pickSigningIdentity(OUT.split("\n")[0]), "Apple Development: Demo User (TEAMAAAAAA)");
    assert.equal(pickSigningIdentity(`  1) ${"C".repeat(40)} "Other cert"`), "Other cert");
    assert.equal(pickSigningIdentity("     0 valid identities found\n"), null);
  });

  it("uses CSC_NAME without probing the keychain", () => {
    const never = () => { throw new Error("must not probe"); };
    assert.deepEqual(resolveSigningIdentity({ CSC_NAME: " My Cert " }, never), { identity: "My Cert", adhoc: false });
    assert.deepEqual(resolveSigningIdentity({ CSC_NAME: "-" }, never), { identity: "-", adhoc: true });
  });

  it("falls back to ad-hoc signing when no identity is installed", () => {
    assert.deepEqual(resolveSigningIdentity({}, () => "     0 valid identities found\n"), { identity: "-", adhoc: true });
    assert.deepEqual(resolveSigningIdentity({ CSC_NAME: "  " }, () => OUT), { identity: "Developer ID Application: Demo Co (TEAMBBBBBB)", adhoc: false });
  });
});
