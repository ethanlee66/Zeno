//! Voice endpoints: speech-to-text on this Mac ([`apple`]) or by the `gemini-api` CLI ([`gemini`]). The engines know
//! nothing of each other; the order, the fallback and the answers are decided here.
use crate::{
    http::{Http, error_code},
    demo,
    i18n::Locale,
    runtime,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

mod apple;
mod gemini;

/// Which engine transcribes first; the other one is the fallback. `false` = gemini-api first.
const LOCAL_FIRST: bool = true;
pub const MAX_AUDIO_BYTES: usize = 12 * 1024 * 1024;
pub const TRANSCRIBE_BODY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub ext: &'static str,
    pub mime: &'static str,
}

const SUPPORTED_AUDIO: &[(&str, AudioFormat)] = &[
    ("audio/webm", AudioFormat { ext: "webm", mime: "audio/webm" }),
    ("webm", AudioFormat { ext: "webm", mime: "audio/webm" }),
    ("audio/ogg", AudioFormat { ext: "ogg", mime: "audio/ogg" }),
    ("ogg", AudioFormat { ext: "ogg", mime: "audio/ogg" }),
    ("audio/wav", AudioFormat { ext: "wav", mime: "audio/wav" }),
    ("audio/wave", AudioFormat { ext: "wav", mime: "audio/wav" }),
    ("audio/x-wav", AudioFormat { ext: "wav", mime: "audio/wav" }),
    ("wav", AudioFormat { ext: "wav", mime: "audio/wav" }),
    ("audio/mp4", AudioFormat { ext: "m4a", mime: "audio/mp4" }),
    ("audio/m4a", AudioFormat { ext: "m4a", mime: "audio/mp4" }),
    ("audio/x-m4a", AudioFormat { ext: "m4a", mime: "audio/mp4" }),
    ("m4a", AudioFormat { ext: "m4a", mime: "audio/mp4" }),
    ("mp4", AudioFormat { ext: "m4a", mime: "audio/mp4" }),
];

fn normalize_mime_token(raw: &str) -> String {
    raw.split(';').next().unwrap_or("").trim().trim_start_matches('.').to_ascii_lowercase()
}

fn lookup_audio_format(raw: &str) -> Option<AudioFormat> {
    let key = normalize_mime_token(raw);
    SUPPORTED_AUDIO.iter().find_map(|(k, fmt)| (*k == key).then_some(*fmt))
}

/// Whether `Content-Type` is accepted by `POST /api/voice/transcribe` (always non-CORS-simple).
pub fn is_allowed_upload_content_type(content_type: &str) -> bool {
    let base = normalize_mime_token(content_type);
    base == "application/octet-stream" || lookup_audio_format(&base).is_some()
}

/// Resolves audio format from HTTP `Content-Type` and optional `?mime=` / `?format=` query parameters.
pub fn resolve_audio_format(
    content_type: &str,
    query_mime: Option<&str>,
    query_format: Option<&str>,
) -> Option<AudioFormat> {
    let base = normalize_mime_token(content_type);
    if let Some(fmt) = lookup_audio_format(&base) {
        return Some(fmt);
    }
    if base != "application/octet-stream" {
        return None;
    }
    if let Some(m) = query_mime.filter(|v| !v.trim().is_empty()) {
        return lookup_audio_format(m);
    }
    if let Some(f) = query_format.filter(|v| !v.trim().is_empty()) {
        return lookup_audio_format(f);
    }
    None
}

fn loc_msg(root: &Path, zh: &'static str, en: &'static str) -> &'static str {
    match runtime::locale(root) {
        Locale::ZhCn => zh,
        Locale::En => en,
    }
}

/// The two engines and their order; tests put fakes here.
struct Engines<'a> {
    speech: apple::Speech,
    /// Looked up only when it is needed.
    gemini: &'a dyn Fn() -> Option<PathBuf>,
    local_first: bool,
}

impl<'a> Engines<'a> {
    fn installed(gemini: &'a dyn Fn() -> Option<PathBuf>) -> Self {
        Self { speech: apple::Speech::installed(), gemini, local_first: LOCAL_FIRST }
    }

    fn transcribe(&self, root: &Path, bytes: &[u8], fmt: AudioFormat) -> Http {
        let local = || self.speech.transcribe(root, bytes, fmt);
        let cloud = || {
            let bin = (self.gemini)().ok_or(gemini::Error::CliMissing)?;
            gemini::transcribe(root, &bin, bytes, fmt, gemini::TRANSCRIBE_TIMEOUT_SECS)
        };
        let answer = |text: String, provider: &str| (200, json!({"ok": true, "text": text, "provider": provider}));
        if !self.local_first {
            let error = match cloud() { Ok(text) => return answer(text, gemini::PROVIDER), Err(error) => error };
            return local().map_or_else(|why| neither_err(root, why, error), |text| answer(text, apple::PROVIDER));
        }
        let why = match local() { Ok(text) => return answer(text, apple::PROVIDER), Err(why) => why };
        match cloud() {
            Ok(text) => {
                let mut out = answer(text, gemini::PROVIDER);
                // The recording left this Mac although it comes first: the owner has to see that, whatever the reason.
                out.1["cloud_fallback"] = json!(true);
                out
            }
            Err(error) => neither_err(root, why, error),
        }
    }

    /// What the status names for transcription. Never starts a download.
    fn status(&self, root: &Path) -> Value {
        let available = |provider: &str| json!({"available": true, "provider": provider});
        let local = self.speech.state(root);
        if self.local_first && local == apple::State::Ready { return available(apple::PROVIDER); }
        match (self.gemini)().ok_or(gemini::Unusable::CliMissing).and_then(|bin| gemini::probe(root, &bin)) {
            Ok(()) => available(gemini::PROVIDER),
            Err(why) if local == apple::State::Unavailable => gemini_unusable(root, why),
            // Also while the language is missing: otherwise nobody could make the recording that starts the download.
            Err(_) => available(apple::PROVIDER),
        }
    }
}

/// The error when both engines refused. Where this Mac can transcribe, a gemini-api that is not set up is not the reason to name.
fn neither_err(root: &Path, local: apple::Refusal, cloud: gemini::Error) -> Http {
    use apple::Refusal;
    if !matches!(cloud, gemini::Error::CliMissing | gemini::Error::Unauthenticated) { return transcribe_err(root, cloud); }
    match local {
        Refusal::Unavailable => transcribe_err(root, cloud),
        Refusal::NotInstalled => error_code(503, "voice_language_preparing", loc_msg(
            root,
            "正在下载本机语音识别所需的语言包，请稍后再试。",
            "Downloading the language for on-device transcription. Try again in a moment.",
        )),
        Refusal::Format => error_code(502, "voice_transcribe_failed", loc_msg(
            root,
            "本机语音识别无法读取 webm 录音，请改用 m4a、ogg 或 wav。",
            "On-device transcription cannot read webm recordings. Use m4a, ogg or wav.",
        )),
        Refusal::Failed => error_code(502, "voice_transcribe_failed", loc_msg(
            root,
            "本机语音识别失败，请重试。",
            "On-device transcription failed. Try again.",
        )),
    }
}

fn unavailable(reason_code: &'static str, reason: &str) -> Value {
    json!({"available": false, "provider": gemini::PROVIDER, "reason_code": reason_code, "reason": reason})
}

pub fn status(root: &Path) -> Http {
    status_with(&Engines::installed(&|| gemini::resolve_binary(root)), root)
}

fn status_with(engines: &Engines, root: &Path) -> Http {
    let mut out = json!({"ok": true, "max_audio_bytes": MAX_AUDIO_BYTES});
    if demo::is_demo(root) {
        out["demo"] = json!(true);
        out["stt"] = unavailable("demo_mode", loc_msg(
            root,
            "演示模式下已停用语音接口，不访问本机凭据。",
            "Voice endpoints are disabled in demo mode so local credentials are never accessed.",
        ));
    } else {
        out["stt"] = engines.status(root);
    }
    (200, out)
}

fn gemini_unusable(root: &Path, why: gemini::Unusable) -> Value {
    match why {
        gemini::Unusable::CliMissing => unavailable(
            "cli_not_found",
            loc_msg(
                root,
                "未检测到 gemini-api CLI，请安装并配置后再使用语音输入。",
                "gemini-api CLI was not found on PATH. Install and configure it to use dictation.",
            ),
        ),
        gemini::Unusable::Timeout => unavailable(
            "timeout",
            loc_msg(
                root,
                "探测 gemini-api 状态超时，请检查本机环境。",
                "Timed out checking gemini-api status.",
            ),
        ),
        gemini::Unusable::CliError => unavailable(
            "cli_error",
            loc_msg(
                root,
                "gemini-api 状态检查失败，请确认 CLI 安装正常。",
                "Failed to check gemini-api status; verify the CLI installation.",
            ),
        ),
        gemini::Unusable::Unauthenticated => unavailable(
            "not_authenticated",
            loc_msg(
                root,
                "gemini-api 尚未配置认证凭据（请先运行 gemini-api configure 或配置 GEMINI_API_KEY）。",
                "gemini-api is not authenticated yet. Run `gemini-api configure` or set GEMINI_API_KEY.",
            ),
        ),
    }
}

fn demo_disabled_err(root: &Path) -> Http {
    error_code(
        503,
        "voice_demo_disabled",
        loc_msg(
            root,
            "演示模式下已停用语音能力，不访问本机凭据。",
            "Voice is disabled in demo mode so local credentials are never accessed.",
        ),
    )
}

fn cli_missing_err(root: &Path) -> Http {
    error_code(
        503,
        "voice_cli_missing",
        loc_msg(
            root,
            "未检测到 gemini-api CLI，请安装并配置后再使用语音输入。",
            "gemini-api CLI was not found. Install and configure it first.",
        ),
    )
}

fn unauthenticated_err(root: &Path) -> Http {
    error_code(
        503,
        "voice_unauthenticated",
        loc_msg(
            root,
            "gemini-api 认证失败，请检查本机 Keychain 或 GEMINI_API_KEY。",
            "gemini-api authentication failed. Check your local Keychain or GEMINI_API_KEY.",
        ),
    )
}

fn transcribe_err(root: &Path, error: gemini::Error) -> Http {
    use gemini::Error;
    let msg = |zh, en| loc_msg(root, zh, en);
    match error {
        Error::CliMissing => cli_missing_err(root),
        Error::Unauthenticated => unauthenticated_err(root),
        Error::Timeout => error_code(408, "voice_timeout", msg("语音转写超时，请稍后重试。", "Voice transcription timed out.")),
        Error::TempDir => error_code(500, "voice_temp_failed", msg("无法创建临时录音目录。", "Failed to create temporary audio directory.")),
        Error::TempFile => error_code(500, "voice_temp_failed", msg("写入临时音频文件失败。", "Failed to write temporary audio file.")),
        Error::Failed(line) => error_code(502, "voice_transcribe_failed",
            line.unwrap_or_else(|| msg("语音转写失败。", "Voice transcription failed.").into())),
        Error::NoOutput => error_code(502, "voice_transcribe_failed", msg("未能读取转写结果。", "Failed to read transcription output.")),
    }
}

pub fn transcribe(
    root: &Path,
    bytes: &[u8],
    content_type: &str,
    query_mime: Option<&str>,
    query_format: Option<&str>,
) -> Http {
    transcribe_with(&Engines::installed(&|| gemini::resolve_binary(root)), root, bytes, content_type, query_mime, query_format)
}

fn transcribe_with(
    engines: &Engines,
    root: &Path,
    bytes: &[u8],
    content_type: &str,
    query_mime: Option<&str>,
    query_format: Option<&str>,
) -> Http {
    if demo::is_demo(root) {
        return demo_disabled_err(root);
    }
    if bytes.is_empty() {
        return error_code(
            400,
            "empty_audio",
            loc_msg(root, "音频内容为空。", "Audio payload is empty."),
        );
    }
    if bytes.len() > MAX_AUDIO_BYTES {
        return error_code(
            413,
            "audio_too_large",
            loc_msg(
                root,
                "录音文件超过 12MB 上限，请缩短录音时长。",
                "Audio exceeds the 12MB upload limit.",
            ),
        );
    }
    let Some(fmt) = resolve_audio_format(content_type, query_mime, query_format) else {
        return error_code(
            415,
            "unsupported_audio_format",
            loc_msg(
                root,
                "不支持的音频格式（仅支持 webm / ogg / wav / m4a）。",
                "Unsupported audio format (supported: webm, ogg, wav, m4a).",
            ),
        );
    };
    engines.transcribe(root, bytes, fmt)
}

#[cfg(test)]
mod tests;
