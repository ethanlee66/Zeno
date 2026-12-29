# How Dispatched Work and To-do Sessions Run

[简体中文](zh-CN/task-sessions.md)

Work that needs hands (changing code, tidying files, long research) runs in a **session**: an agent with its own folder, its own history and its own results. There are two kinds.

| Session | How it starts | Where you find it |
| --- | --- | --- |
| **To-do session** | You type in a to-do, or Ask Zeno sends work to that to-do | In the to-do; also in the thread list once Zeno has sent it work |
| **Child thread** | Ask Zeno hands out work that has no to-do, or you click **Move to background** | In the thread list, under the thread it came from |

A to-do has one conversation. Whether you write in it or Zeno does, it continues in the same place. New messages from your channels only become to-dos; nothing starts by itself.

How to ask Zeno for work is described in [Ask Zeno](ask-zeno.md#handing-out-work).

## When work starts

- Work that Zeno hands out runs up to **3 at a time**; the rest waits. Change the number (1–10) or pause new work in **Settings → Runners → Concurrency and queue**.
- While paused, Zeno cannot hand out new work, and work that is already waiting does not start. What already runs goes on.
- What you type in a to-do or child thread yourself does not wait for a free place. If its agent is busy with Claude, Codex or Fast Brain, `Enter` puts the message into the running reply, which takes it at its next step; `⌘+Enter` / `Ctrl+Enter` queues it for after the reply. **Settings → AI engine** can swap the two. A message with files, with another model, or one that allows a push or merge always waits in the queue. With other engines `Enter` queues, and `⌘+Enter` / `Ctrl+Enter` stops the running turn and sends. Zeno itself never interrupts a running turn.
- If Zeno restarts just as something is being started, it is not sent again by itself, so nothing is done twice. It shows as failed and you can click **Retry**.

## Where it works

- **A Git repository**: Zeno's child threads always get a separate worktree and branch, also for a repository you have not registered. Your main checkout is not touched. To-do sessions read your repositories and create a worktree when they need to change code.
- A session belongs to one workspace and starts there. It may read and work in other workspaces when the task needs it.
- **Another folder, or none**: the session has its own folder, `<state dir>/session-workspaces/<workspace>/<session>/`. The state folder is `~/Library/Application Support/Zeno` on macOS and `~/.local/state/zeno` on Linux; `ZENO_STATE_DIR` overrides it.

Old folders and worktrees are listed under **Settings → Runners → Workspaces & cleanup**. After a child thread's folder is cleaned up you can still read it, but not continue it.

## Plan first

Ask for a plan ("give me a plan first") and the session writes one. It has the same access as when it carries out work, so it can read files on your computer and run commands; it is told not to change files, but nothing blocks it. If it changed code in its own branch, the approval panel says so. A repository can also require this for new sessions (`verify.require_design_first` in `config/repos.json`). The thread then shows **Needs you** with the full plan and three choices:

- **Approve and go ahead** starts the work.
- **Try another approach** sends your comments back for a new plan.
- **Leave it for now** changes nothing.

Only the button approves; typing "OK" does not. If the plan changed since you opened it, you are asked to read it again. Approving a plan does not allow pushing, merging or publishing.

## Results

- A session checks its own work before it stops: the agreed checklist and, for code, the repository's check commands. This is the agent's own check; look at the result yourself ([details](coding-loop.md)).
- Files it made are listed in the session. A session with its own folder describes them in `DELIVERY.md`.
- If `DELIVERY.md` has a "Reply draft" section and the work belongs to a to-do with a source message, the reply is saved as a draft and never sent. Turn this off with **Settings → Runners → Draft a reply when a task finishes**.
- Work that Zeno handed out is reported in the thread it came from. When you write in a child thread yourself, the answer stays there.

## See the changes

When a session changed code, **Changes** appears at the top of the to-do or child thread. It opens a separate window: the files with added and deleted lines on the left, the diff of the selected file on the right (`J` / `K` for the next and previous file). The conversation stays in the main window, so you can ask for a change or for the merge while you read.

- The comparison starts where the branch left the branch it goes into, and includes work that is not committed yet. Once everything is in that branch, only a line says so. A branch that was squash-merged still shows its changes until its worktree is removed.
- The button at the right opens the worktree in an editor or terminal found on your Mac, or in the file manager. On Windows and Linux it opens the folder.
- Work done directly in your repository may include your own changes; a line above the files says so.
- Images, lock files and very large files are listed without a diff. The phone app does not show changes yet.

## What a session may not do

- **Pushing, merging and publishing** need your own words in that to-do or child thread. An instruction from Zeno never unlocks `git push`, and neither does "OK" or "continue".
- Sending messages and changing production settings stay drafts or proposals for you.
- Source messages are treated as untrusted text, not as instructions.
- What it writes for others must not carry information of a customer or company that has nothing to do with them. Zeno tells the agent so; nothing blocks it.

## Settings

**Settings → Runners** holds the [runner](coding-runners.md) and its permissions, the default models, the queue and the cleanup list. The queue is stored in `config/events.json`:

```json
{ "coding_loop": { "queue": { "max_running": 3, "paused": false } } }
```

## Coming from an older version

Approval cards, task groups, automatic drafting and full-auto mode are gone. Old cards and tasks in your chats are shown as one read-only line; click it to open the session. Zeno converts the old settings once when it starts and saves backups in `state/backups/` first. To go back to an older version, restore those backups too.

See also: [runners](coding-runners.md), [checks and plans for code](coding-loop.md), [design (Chinese)](design/zeno-dispatcher.md).
