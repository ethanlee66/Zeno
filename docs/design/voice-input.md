# 语音输入（本机转写，`gemini-api` 兜底）

> **English summary:** Dictation for the message boxes of the console and the phone. A recording is transcribed on the Mac itself by the `zeno-speech` helper (macOS 26 or later, `SpeechTranscriber`); if that is not possible, by Google's official [Gemini API CLI (`gemini-api`)](https://ai.google.dev/gemini-api/docs/cli), if you have set it up. In that case the recording goes to Google under your own API key, and Zeno says so every time. Without either engine there is no microphone button and no shortcut. The document below is in Chinese.

使用方法与配置见 [configuration.md](../configuration.md#dictation)（[中文](../zh-CN/configuration.md#语音输入)）。没有朗读功能。

## 1. 转写引擎

| 引擎 | 条件 | 录音去向 |
|---|---|---|
| `apple`：随桌面端打包的 `zeno-speech` | macOS 26 及以上，系统支持当前语言 | 不离开这台 Mac |
| `gemini-api`：Google 官方的 [Gemini API CLI](https://ai.google.dev/gemini-api/docs/cli) | 已安装并配置自己的 API key（`gemini-api auth login` 或 `GEMINI_API_KEY`） | **上传到 Google**，用你自己的 API key |

- 顺序由 `backend/src/engines/voice/mod.rs` 的 `LOCAL_FIRST` 决定，另一个引擎兜底；`apple.rs` 与 `gemini.rs` 各管一个引擎，互不知道对方。本机识别最多等 20 秒。语言跟随 Zeno 的界面语言。
- **只有 `gemini-api` 会让录音离开本机。** 本机优先时，只要录音交给了 `gemini-api`（不论原因），接口就返回 `cloud_fallback: true`，控制台与手机每次都提示；控制台麦克风按钮的说明也写明当前是本机还是云端转写。
- 本机识别到静音时得到空文本，不算失败，不会上传。
- 语言包未安装时，第一次录音会在后台下载语言包，这一次先用 `gemini-api`；没有可用的 `gemini-api` 时提示稍后再试。
- `zeno-speech` 能读 AAC m4a、ogg/opus、wav；读不了 webm，也读不了装在 mp4 里的 opus。所以控制台优先录 `audio/mp4;codecs=mp4a.40.2`（只写 `audio/mp4` 时 Chromium 会录成 opus）。
- 录音只写入临时目录，转写完即删；录音与转写文本都不写日志。凭据只由 `gemini-api` 自己保管，Zeno 不读取也不返回。

已知限制：中英混说时，英文技术词识别较差；`contextualStrings` 热词对 `SpeechTranscriber` 不起作用（macOS 26.1 实测）。

## 2. 什么时候显示

`GET /api/voice/status` 的 `stt` 报告 `available`、`provider` 与不可用原因 `reason_code`。

| 状态 | 控制台 | 手机 |
|---|---|---|
| 有可用引擎 | 麦克风按钮 + `⌘⇧D`（Windows / Linux 为 `Ctrl+Shift+D`） | 麦克风按钮 |
| 没有任何引擎（`cli_not_found`） | 按钮、快捷键、快捷键列表里的说明都不出现，按键留给浏览器 | 不出现 |
| 装了 `gemini-api` 但用不了（`not_authenticated`、`timeout`、`cli_error`） | 按钮变灰，说明里写原因；点击会重新检查 | 不出现 |
| 演示模式（`demo_mode`） | 不出现，也不访问本机凭据 | 不出现 |
| 状态还没读到 | 不出现，也不占位置 | 不出现 |

录音或转写进行中，控件始终保留，不受状态变化影响。引擎不存在时，每次打开带输入框的页面会重新询问，所以装好后不必重启。

## 3. 输入方式

- 快捷键：按住说话，或点按开始、再点按停止；`Esc` 取消。
- 转写结果接在输入框已有文字后面。只有「问 Zeno」可以选「转写后自动发送」；待办会话与子话题只填字，因为那里的消息会让 agent 开始干活。
- 转写失败时保留录音，可以重试或丢弃。单次录音最长 5 分钟、12 MB。
- 手机把录音交给电脑转写，结果只填入输入框；需要该手机有操作权限。

## 4. 代码位置

| 层 | 位置 |
|---|---|
| 后端 | `backend/src/engines/voice/`；路由 `GET /api/voice/status`、`POST /api/voice/transcribe`；手机放行规则在 `backend/src/server/remote/policy.rs` |
| 本机识别程序 | `desktop/native/zeno-speech/main.swift`，由 `desktop/scripts/build-speech-helper.mjs` 编译 |
| 控制台 | `web/src/components/voice/`（`dictation.ts` 是状态机，`microphone.ts` 录音，`voiceStore.ts` 决定是否显示，`dictationKeys.ts` 处理按键） |
| 桌面端 | `desktop/src/main/permissions.ts`：只有本机控制台页面能申请麦克风，且只限音频 |
| 手机端 | `mobile/src/voice/`；上传白名单在 `LinkHttp.kt` |

## 5. 构建

- `zeno-speech` 需要 macOS 26 SDK（Xcode 26）。编译不了时只给出警告，其余照常打包，这样的安装包没有本机转写。
- 单独编译：`node desktop/scripts/build-speech-helper.mjs [--arch arm64|x64]`。
- 从源码运行时，后端依次查找 `ZENO_SPEECH_BIN`、与 `zeno-server` 同目录的 `zeno-speech`、`desktop/native/bin/zeno-speech`。`ZENO_GEMINI_API_BIN` 指定 `gemini-api` 的位置。
