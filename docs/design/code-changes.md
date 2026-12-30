# 代码变更面板

> **English summary:** Shows what a to-do's session or a child topic changed in code, in a window next to the conversation, so the owner can read the diff before asking for a merge or push. Read-only: git is only queried, never written. The document below is in Chinese.

> 状态：已实现（2026-12-26）；2026-12-28 从会话页里的切换视图改为独立窗口。

## 1. 主人看到什么

- 待办详情和子话题的顶栏多一个「变更 N」按钮；没改代码时不出现。
- 会话末尾有一行「改了 N 个文件 +a −b · 查看变更」。两处都打开变更窗口。
- 变更窗口左边是文件树：每个仓库一组，写明分支、对比对象、未提交文件数；只有一个子目录的目录并成一行；可以按路径筛选。右边是选中文件的差异，上方有路径、第几个文件、上一个 / 下一个（`K` / `J`，焦点在文件树时也可用方向键）和「用 Cursor 打开 ▾」。
- 会话留在主窗口，边看边说。变更窗口只有一个：看另一个会话时换成它，再点同一个会话只是把窗口带到前面，不丢正在看的文件。窗口记住大小和位置；主窗口隐藏后它还在。
- 浏览器里用弹出窗口打开同一个页面（`/changes.html?domain=…&todo_id=…`，标题放在 `#` 后面，不进请求）。
- 不放合并、推送按钮：仍由主人在会话里亲口放行（[owner-habits.md](owner-habits.md)）。

| 情况 | 显示 |
|---|---|
| 直接在原仓库里改 | 仓库名下方固定提示「直接在原仓库里改的，可能混有你自己的改动」 |
| 改了多个仓库 | 按仓库分组 |
| 已全部合入 | 只留一句「改动都已在 main 里」（工作树已清理时补一句） |
| 二进制、锁文件、超大文件 | 只列名字和行数，选中后说明不显示的原因 |

第一版不做：行内评论、逐块撤销、手机端。手机的远程接口默认拒绝未登记的路径，不需要额外处理。

## 2. 和什么比

一律从「这条分支和目标分支分开的位置」算起，不用任务开始时的提交：分支中途并入主分支后，旧起点会把别人的改动也算进来（真实数据里有一条显示成 1038 个文件）。

工作树（`isolated: true`）：

1. 候选目标依次为：记录里的 `base_ref`、它去掉 `origin/` 的本地分支、`merge_watch::target_branch`（`origin/main` 等）、后者的本地分支。没有远程仓库时用本地的 `main` / `master`。跳过空值、`HEAD`、提交 ID、和当前分支同名的（含 `origin/<当前分支>`）、解析不出的。
2. 对每个候选算 `merge-base(候选, HEAD)`，取离 HEAD 最近的（`rev-list --count 候选..HEAD` 最小，相同取靠前的）。
3. 一个候选都没有时，用记录的 `base_sha`，但它必须是 HEAD 的祖先；再不行用 `branch_fork_point`；都没有就返回该仓库 `error: "no_base"`。
4. 差异 = 工作树相对 base 的全部改动，含已提交、未提交、未跟踪。
5. `merged`：没有任何差异、没有未提交的东西、有目标分支，且起点（`base_sha`，缺失时用建分支的提交）是 HEAD 的真祖先。

已知局限：squash 合并的分支在工作树清理前仍会列出差异；自己没有提交、只是快进到新 main 的分支也会显示成已合入。

工作树目录已不在：取分支当前提交，否则取记录的 `head_sha`。若它在某个候选里、且 `base_sha` 是它的真祖先，返回 `merged: true, removed: true`；否则这一项不返回。

直接在原仓库里改（`isolated: false`，`workspace_kind = repo`，且目录是 git 仓库）：base 为 `base_sha`。会话还在跑时，`base_sha` 不可用就用 HEAD。会话结束后，只算到最后一轮收割时间为止的提交，不把主人后来的改动算进来；起点不可用时分不清是谁改的，不显示。

会话目录（`session_dir`）没有代码，不返回。同一条待办的多份会话记录按工作树真实路径去重，新的在前；同一工作树取最新一份记录的数据。`attached_worktrees` 也算。

## 3. 接口

三个接口都用 `domain` 加 `todo_id` 或 `proposal_id` 定位。目录一律由服务端从会话记录得出，请求里不收目录（文件名只能指向该目录内有改动的文件）。`domain` 为空或 `all`、记录不存在、ID 格式不对，按现有接口的方式拒绝。

### `GET /api/sessions/changes`

```jsonc
{
  "ok": true,
  "running": false,            // 会话有一轮正在跑
  "repos": [{
    "id": "3f0c…",            // 工作树真实路径的 sha256 前 16 位
    "name": "report-service", "path": "/…/worktree", "branch": "zeno/fix-export" /* 或 null */,
    "target": "main" /* 去掉 origin/；直接改时为 null */, "isolated": true,
    "merged": false, "removed": false,
    "base": "5e89…", "end": null,   // 比较的起止提交；end 为 null 表示比到磁盘上的文件。读单个文件时原样带回
    "uncommitted": 1,          // 未提交或未跟踪的文件数
    "additions": 17, "deletions": 5, "total_files": 3,
    "files": [{                // 最多 500 个，按路径排序
      "path": "a/b.rs", "old_path": null /* 改名时有值 */,
      "status": "modified",    // added | modified | deleted | renamed
      "additions": 6 /* 二进制、超过 1 MB 的未跟踪文件为 null */, "deletions": 4,
      "uncommitted": true,
      "view": "text",          // text | binary | generated（锁文件、压缩产物）| large（增删合计 > 2000 行，或未跟踪文件 > 1 MB）| link
      "stamp": "9c1d…"         // 内容一变就变（已提交的用 git 对象 ID，否则用修改时间加大小），行数没变也能看出来
    }],
    "error": null              // 或 "no_base" | "git_failed"
  }],
  "apps": [{ "id": "cursor", "name": "Cursor", "kind": "editor" }]   // kind: editor | terminal | folder
}
```

没有任何可显示的内容时 `repos` 为空数组。

### `GET /api/sessions/changes/file`

另加列表给出的 `repo`（即 `id`）、`base`、`end`、`path`、`old_path`（后三个里 `end`、`old_path` 没有就不带）。服务端不再重算整个列表，只对这一个文件跑一次 git。`repo` 必须属于这个会话，`base`、`end` 必须是提交 ID（否则 400）；这个文件没有改动或不在仓库里返回 404，`view` 不是 `text` 返回 409。

```jsonc
{ "ok": true, "hunks": [{
    "old_start": 44, "new_start": 44, "heading": "pub fn export(…)",
    "lines": [[" ", "    let rows = …"], ["-", "…"], ["+", "…"]]   // 行尾换行去掉；"\ No newline…" 忽略
}] }
```

单行超过 2000 字截断并加 `…`。

### `POST /api/sessions/changes/open`

`{domain, todo_id | proposal_id, repo, app}`。`app` 必须在当前可用列表里。macOS 用 `/usr/bin/open -a`；`folder` 打开目录。

## 4. 安全和开销

- 代码在 `backend/src/work/sessions/changes/`：`places`（会话在哪些目录干过活）、`compare`（和什么比）、`files`（改动文件和单个差异）、`mod`（接口）。打开应用在 `backend/src/work/open_in.rs`。
- 窗口页面在 `web/src/changes/`，会话里的入口和两边共用的在 `web/src/components/changes/`（窗口引用它，反过来不行）。桌面端在 `desktop/src/main/changesWindow.ts`，和更新窗口共用 `pageWindow.ts`。
- git 只读：`GIT_OPTIONAL_LOCKS=0`（已在 `git_env`），不和正在干活的 Agent 抢锁；加 `--no-ext-diff --no-textconv --literal-pathspecs`，并关掉 `core.fsmonitor`，不执行仓库里配置的这些外部程序。例外是内容过滤器（如 LFS），git 比较文件时仍会用到。
- 未跟踪文件只读工作树内的普通文件，不跟随符号链接（`git_tools::safe_regular_file`）。
- 差异正文不写日志。
- 主窗口只在打开待办、一轮结束、窗口重新获得焦点时查。变更窗口看得见时，会话在跑（`running`）每 5 秒查一次，空闲时每 15 秒（只为发现下一轮开工）；被完全挡住或最小化时不查。一次查询要跑好几条 git（约 470 个改动文件时 0.1 秒 CPU），所以空闲时放慢。单个文件的差异选中才取，之后只有 `stamp` 或起止提交变了才重取。
