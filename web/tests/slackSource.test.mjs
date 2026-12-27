import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { extractCardSource, parseRowDisplay, sourceChannelFromId } = await load("src/utils/cockpit.ts");
const { MESSAGE_ID_RE, stripInternalIds } = await load("src/utils/richText.tsx");
const { collectorKeychainService, extractConfiguredSources } = await load("src/utils/sourceSetup.ts");
const { defaultKeychainService, scopeSummary } = await load("src/components/sources/CollectorBlock.tsx");
const { tr } = await load("src/i18n/index.tsx");

const ID = "slack:T01ABC-C02DEF-1766712345-123456";

test("a Slack message id is recognised with its case, and only as a whole", () => {
  assert.equal(sourceChannelFromId(ID), "slack");
  assert.equal(sourceChannelFromId("Slack:T01ABC-C02DEF-1766712345-123456"), null);
  assert.equal(MESSAGE_ID_RE.exec(ID)?.[1], ID);
  for (const bad of ["SLACK:T01-C02-1-2", "slack:", `${ID} x`, "slack:T01/C02"]) assert.equal(MESSAGE_ID_RE.test(bad), false, bad);
});

test("Slack ids do not show up in readable text", () => {
  assert.equal(stripInternalIds(`Reply to Alice (\`${ID}\`)`), "Reply to Alice");
  assert.equal(stripInternalIds(`Slack · #design · \`${ID}\``), "Slack · #design");
});

test("the source line of a to-do names the Slack conversation", () => {
  const sourceOf = (line) => { const { channel, peer, label } = extractCardSource([line], [ID]); return { channel, peer, label }; };
  const expected = { channel: "slack", peer: "#design", label: "Slack · #design" };
  assert.deepEqual(sourceOf(`- 来源：Slack · #design · \`${ID}\``), expected);
  assert.deepEqual(sourceOf(`- Source: Slack · #design (${ID})`), expected);
  assert.deepEqual(sourceOf("- 来源：Slack 频道 #design"), expected);
});

test("without a source line the id tells the channel", () => {
  const { channel, channelLabel } = extractCardSource([], ["id:abc", ID]);
  assert.deepEqual([channel, channelLabel], ["slack", "Slack"]);
});

test("a Slack prefix in a title becomes its context", () => {
  assert.deepEqual(parseRowDisplay("Slack「design」：确认新版首页的上线时间"), { title: "确认新版首页的上线时间", context: "design" });
});

test("a Slack connection set up in chat gets its card and token name", () => {
  const call = { name: "configure_source", arguments: { kind: "slack", domain: "work" }, status: "complete" };
  assert.deepEqual(extractConfiguredSources([call]), [{ domain: "work", kind: "slack" }]);
  assert.equal(collectorKeychainService("work", "slack"), "zeno-work-slack-token");
  assert.equal(defaultKeychainService("work", "slack", "work-slack", true), "zeno-work-slack-token");
  assert.equal(defaultKeychainService("work", "slack", "work-slack-2", false), "zeno-work-slack-work-slack-2-token");
});

test("the scope line counts watched and excluded conversations", () => {
  const m = tr().settings.domains.scope;
  assert.equal(scopeSummary("slack", {}, []), m.slackDefault);
  assert.equal(
    scopeSummary("slack", { watch_channels: ["a", "b", " "], exclude_channels: ["hr"] }, []),
    [m.slackDefault, m.slackWatched(2), m.slackExcluded(1)].join(" · "),
  );
});
