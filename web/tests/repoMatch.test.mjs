import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { namedRepo } = await load("src/utils/repoMatch.ts");

const repo = (name, extra = {}) => ({ name, path: `/code/${name}`, exists: true, is_git: true, keywords: [], source: "registered", ...extra });
const repos = [
  repo("budget-bi", { keywords: ["bi", "报表"] }),
  repo("workbench", { keywords: ["流程"] }),
  repo("news-feed", { cnb_repo: "org/team/news" }),
  repo("gone", { exists: false }),
];
const named = (text) => namedRepo(text, repos)?.name ?? null;

test("keywords and parts of words name no repository", () => {
  assert.equal(named("清理 feat/bind-custom 分支和 ~/.local/bin"), null);
  assert.equal(named("按官方流程升级，顺便看下报表"), null);
  assert.equal(named("删除 news-feed-20261124 和 old_budget-bi 备份"), null);
  assert.equal(named(""), null);
});

test("a full name or remote does, whatever stands around it", () => {
  assert.equal(named("排查报表导出（BUDGET-BI）群里的问题"), "budget-bi");
  assert.equal(named("修复budget-bi的导出"), "budget-bi");
  assert.equal(named("看一下 https://cnb.cool/org/team/news/-/pulls/12"), "news-feed");
});

test("several names are nobody's, a remote settles it, a missing folder does not count", () => {
  assert.equal(named("budget-bi 和 workbench 都要改"), null);
  assert.equal(named("org/team/news 的改动参考 budget-bi"), "news-feed");
  assert.equal(named("gone 要修"), null);
});
