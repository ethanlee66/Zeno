# WeChat adapter protocol (`inbox/wechat/`)

To keep Zeno's "brain" decoupled from how WeChat messages are obtained, every WeChat-channel message is delivered as a standard JSON / JSONL / Markdown / TXT file into `inbox/wechat/queue/`. `zeno-sync` (`--only wechat`; the desktop app's Watch also triggers it when new files appear) reads them, assigns buckets according to `buckets.json` (e.g. `私聊` / `Work` / `Side`; when the file is missing, `buckets.example.json` is **not** read and every chat goes to the fallback bucket), de-duplicates, and accumulates today's delta. The fallback bucket name is `default_bucket` from `buckets.json`, or the built-in `私聊` ("private chats") when unset; older records without a `bucket` field also count towards the fallback bucket. You normally don't edit `buckets.json` by hand: set the WeChat routing rules (which chats go to which workspace) in the console's Settings or ask Zeno in chat; they are stored there with stable bucket names.

> There is no separate `inbox/manual/` collector: drop manual notes into `inbox/wechat/queue/` as in option 1, or press `N` in the console to add a todo directly.

## Option 1: one-second drop from the command line / Shortcuts

A `.md` / `.txt` file becomes one message: the file name (without extension) is the chat name, the sender is `manual`, and the time is the file's modification time.

```bash
# Put the clipboard (a chat excerpt copied from WeChat) into the queue as a message from "client-group" and sync now
pbpaste > "inbox/wechat/queue/client-group.md" && backend/target/release/zeno-sync --only wechat

# Plain text (use the JSON format of option 2 when you need a sender or other fields)
echo "Customer reports occasional timeouts on one node; confirm by Friday" > "inbox/wechat/queue/presales-group.txt"
```

## Option 2: standard JSONL drop protocol (bots, enterprise WeChat robots, custom local sources)

Write any `.jsonl` file into `inbox/wechat/queue/` (one message per line; a `.json` file may hold a single object or an array of objects):

```json
{"id": "msg_001", "timestamp": "2026-12-03T11:30:00+09:00", "chat_name": "Project core group", "chat_type": "group", "sender": "Alice", "content": "Let's confirm the 12-01 release issue this afternoon"}
```

Fields:
- `id` (optional): unique message ID; when missing, `timestamp + chat_name + sender + content` is hashed for de-duplication.
- `timestamp`: ISO-8601 string or Unix timestamp in seconds.
- `chat_name`: chat name or contact remark (matched against the `buckets.json` rules and the ignore list).
- `chat_type`: `p2p` or `group` (default `p2p`).
- `sender`: sender name.
- `content`: message text or transcription.
- `bucket` (optional): explicit bucket; when omitted, `buckets.json` decides.
