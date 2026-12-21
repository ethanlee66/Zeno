# 后台服务（macOS）

[English](../background-services.md)

控制台可以手动运行（`zeno-server`），但事件驱动分拣、提醒与夜间任务需要一个托管者。下面两种方式**二选一，不要同时运行**（两边会各起一份服务、抢 3721 端口）。

## 方式 A：桌面端（推荐）

`Zeno.app` 托盘常驻、`⌘⇧J` 全局唤醒、可开机自启，托管：

- Web 控制台（`zeno-server`，崩溃按退避重启）；
- 飞书事件流与可选的飞书机器人；
- 0-Token 预筛（每 `triage_prescreen.interval_minutes` 分钟，默认 30）；
- `inbox/wechat/queue/` 的 Watch；
- 兜底预检（工作日 12:30 与 18:30）；
- 按 `due:` 弹提醒（`config/events.json` 的 `schedules.reminders`，默认每 2 分钟）；
- 每日整理（每天 23:00，`zeno-event-router --mode housekeeping`，日志 `state/launchd-housekeeping.log`）：纯确定性逻辑、不调用 AI——归档 3 天前已完成的待办、提出周期规则建议、每周一次记忆体检（`config/memory.json` 开启 `checkup.weekly` 且距上次至少 7 天）、同步搜索索引。时间固定，夜间记忆整理关闭时也照常运行；
- 夜间记忆整理（`memory-dream`，时间取 `config/memory.json` 的 `dreaming.time`，默认 23:30；`dreaming.mode` 为 `"off"` 时不运行）。

```bash
cd desktop && pnpm install
node scripts/install-macos.mjs                          # 构建并安装 /Applications/Zeno.app
node scripts/install-macos.mjs --switch-from-launchd    # 已装过 launchd 任务时用这个
```

细节（代码 / 数据目录解析、签名、设置）见 [desktop/README.md](../../desktop/README.md)。

## 方式 B：launchd

```bash
ZENO_LAUNCHD_PREFIX=com.yourname.zeno bash scripts/install_launchd.sh --dry-run   # 只生成并校验 plist
bash scripts/install_launchd.sh      # 安装 <prefix>.{web,watch,prescreen,catchup,feishu-events}
bash scripts/uninstall_launchd.sh
```

- 标签前缀取 `ZENO_LAUNCHD_PREFIX` > `config/runtime.json` 的 `launchd_prefix` > `com.zeno`。
- 任务的 PATH 为 `runtime.json` 的 `extra_path` + Homebrew / 系统目录；`http_proxy` 仅在可连通时注入给采集子进程。
- launchd 只安装上述五个任务；提醒、每日整理与夜间记忆整理由桌面端托管。
- Ask Zeno 的 Fast Brain 对话会从代码目录启动一个 Node worker：先执行一次 `pnpm --dir pi-worker install --frozen-lockfile && pnpm --dir pi-worker build`（更新代码后重新构建），并确保任务 PATH 上有 Node ≥ 22.19（或用 `ZENO_PI_NODE` 指定 node 可执行文件）。

## 通用说明

- 数据目录默认就是仓库本身，可用 `ZENO_ROOT` 指向别处，实现代码与数据分离。
- 两种方式的日志都在 `state/launchd-*.log`（沿用旧文件名）。
- 重启服务用托盘菜单或控制台「设置 → 运行状态」。
- 不调用 AI 预览路由：`backend/target/release/zeno-event-router --mode prescreen --dry-run`。
