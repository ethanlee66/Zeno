//! The local `gemini-api` CLI: login state and speech-to-text.
//! Credentials stay inside `gemini-api` (OS Keychain / `GEMINI_API_KEY` / CLI config) and are never logged or returned.
use super::AudioFormat;
use crate::{platform, runtime, util};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) const PROVIDER: &str = "gemini-api";
const STATUS_TIMEOUT_SECS: f64 = 8.0;
pub(super) const TRANSCRIBE_TIMEOUT_SECS: f64 = 60.0;
/// Exit code of the CLI.
const EXIT_UNAUTHENTICATED: i32 = 3;

/// Why the CLI cannot be used at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unusable {
    CliMissing,
    Timeout,
    CliError,
    Unauthenticated,
}

/// Why a transcription failed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    CliMissing,
    Unauthenticated,
    Timeout,
    TempDir,
    TempFile,
    /// The first line the CLI printed about it, without secrets.
    Failed(Option<String>),
    /// The CLI reported success but left no result.
    NoOutput,
}

pub(super) fn resolve_binary(root: &Path) -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("ZENO_GEMINI_API_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let expanded = util::expand(trimmed);
            if platform::has_path_sep(trimmed) {
                return platform::resolve_explicit_binary(&expanded);
            }
            return platform::resolve_in_dirs(trimmed, &runtime::cli_search_paths(root));
        }
    }
    platform::resolve_in_dirs(PROVIDER, &runtime::cli_search_paths(root))
}

/// Reads `gemini-api whoami --output-format json --no-interactive` (or its plain text): whether a key or token is set.
/// Never retains or returns any key material (even masked values).
fn is_authenticated(stdout: &str) -> bool {
    let is_set = |source: &str| !source.trim().is_empty() && !source.trim().eq_ignore_ascii_case("unset");
    if let Ok(doc) = serde_json::from_str::<Value>(stdout)
        && let Some(credentials) = doc["credentials"].as_object()
    {
        return ["api-key", "access-token"].iter()
            .any(|key| credentials.get(*key).and_then(|c| c["source"].as_str()).is_some_and(is_set));
    }
    stdout.lines().map(str::trim)
        .filter(|line| line.starts_with("--api-key") || line.starts_with("--access-token"))
        .filter(|line| !line.to_ascii_lowercase().contains("(not set)"))
        .filter_map(|line| line.split_once('[')?.1.split_once(']'))
        .any(|(source, _)| is_set(source))
}

fn sanitize_cli_error(stderr: &str) -> Option<String> {
    let first = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let redacted = util::redact_secret_patterns(first);
    // Also scrub masked key tokens like AQ******Ng if any appear in CLI stderr.
    let scrubbed = util::replace(r"[A-Za-z0-9_-]{2,8}\*{4,}[A-Za-z0-9_-]{2,8}", &redacted, "<redacted>");
    Some(util::clip(&scrubbed, 200))
}

/// Whether the CLI works and has credentials.
pub(super) fn probe(root: &Path, bin: &Path) -> Result<(), Unusable> {
    let args = vec![
        bin.to_string_lossy().into_owned(),
        "whoami".into(),
        "--output-format".into(),
        "json".into(),
        "--no-interactive".into(),
    ];
    let out = runtime::run(root, &args, STATUS_TIMEOUT_SECS, None, None);
    match out.code {
        0 => {}
        127 => return Err(Unusable::CliMissing),
        124 => return Err(Unusable::Timeout),
        _ => return Err(Unusable::CliError),
    }
    if is_authenticated(&out.stdout) { Ok(()) } else { Err(Unusable::Unauthenticated) }
}

fn check(out: &runtime::Output) -> Result<(), Error> {
    match out.code {
        0 => Ok(()),
        127 => Err(Error::CliMissing),
        124 => Err(Error::Timeout),
        EXIT_UNAUTHENTICATED => Err(Error::Unauthenticated),
        _ => Err(Error::Failed(sanitize_cli_error(&out.stderr))),
    }
}

/// The file the CLI wrote: `expected`, else another one inside `dir` whose path it printed.
fn output_file(dir: &Path, expected: PathBuf, stdout: &str) -> PathBuf {
    if expected.is_file() { return expected; }
    let printed = PathBuf::from(stdout.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(""));
    if printed.starts_with(dir) && printed.is_file() { printed } else { expected }
}

pub(super) fn transcribe(root: &Path, bin: &Path, bytes: &[u8], fmt: AudioFormat, timeout_secs: f64) -> Result<String, Error> {
    let tmp = tempfile::Builder::new().prefix("zeno-voice-stt-").tempdir().map_err(|_| Error::TempDir)?;
    let in_path = tmp.path().join(format!("input.{}", fmt.ext));
    let out_path = tmp.path().join("transcript.txt");
    std::fs::write(&in_path, bytes).map_err(|_| Error::TempFile)?;
    let args = vec![
        bin.to_string_lossy().into_owned(),
        "transcribe".into(),
        "-i".into(),
        in_path.to_string_lossy().into_owned(),
        "--mime-type".into(),
        fmt.mime.into(),
        "--format".into(),
        "text".into(),
        "--no-speakers".into(),
        "--no-timestamps".into(),
        "--out".into(),
        out_path.to_string_lossy().into_owned(),
        "--no-interactive".into(),
    ];
    let res = runtime::run(root, &args, timeout_secs, Some(tmp.path()), None);
    check(&res)?;
    let text = std::fs::read_to_string(output_file(tmp.path(), out_path, &res.stdout)).map_err(|_| Error::NoOutput)?;
    Ok(text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Google-API-key-shaped fake, assembled at runtime so the source never holds a key-like literal
    /// (the export leak scan flags those).
    fn fake_key(rest: &str) -> String {
        format!("{}{rest}", ["AI", "za"].concat())
    }

    #[test]
    fn parse_whoami_never_leaks_keys_and_handles_json_and_text() {
        let authed_json = r#"{"credentials":{"access-token":{"source":"unset","value":"(not set)"},"api-key":{"source":"keyring","value":"AQ******Ng"}}}"#;
        assert!(is_authenticated(authed_json));
        let unset_json = r#"{"credentials":{"access-token":{"source":"unset","value":"(not set)"},"api-key":{"source":"unset","value":"(not set)"}}}"#;
        assert!(!is_authenticated(unset_json));
        let text_authed = "Credentials:\n  --api-key [env] AQ******Ng\n  --access-token [unset ] (not set)\n";
        assert!(is_authenticated(text_authed));
        let text_unset = "Credentials:\n  --api-key [unset ] (not set)\n";
        assert!(!is_authenticated(text_unset));

        let sanitized = sanitize_cli_error(&format!("error: api_key={} failed AQ******Ng", fake_key("SyDummyKeyAbcdefghijklmnop"))).unwrap();
        assert!(!sanitized.contains(&fake_key("SyDummyKey")), "{sanitized}");
        assert!(!sanitized.contains("AQ******Ng"), "{sanitized}");
        assert_eq!(sanitize_cli_error(" \n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn fake_cli_exercises_status_transcribe_and_error_paths() {
        let root = util::test_root();
        let bin = root.path().join("fake-gemini-api.sh");
        let script = r#"#!/bin/sh
cmd="$1"
shift
if [ "$cmd" = "whoami" ]; then
  printf '{"credentials":{"api-key":{"source":"keyring","value":"__FAKE_KEY__"}}}\n'
  exit 0
fi
if [ "$cmd" = "transcribe" ]; then
  out=""
  while [ $# -gt 0 ]; do
    if [ "$1" = "--out" ]; then out="$2"; shift 2; continue; fi
    shift
  done
  printf '你好，Zeno！\n' > "$out"
  printf '%s\n' "$out"
  exit 0
fi
exit 2
"#;
        std::fs::write(&bin, script.replace("__FAKE_KEY__", &fake_key("SecretAbcdefghijklmnopqrst"))).unwrap();
        platform::set_executable(&bin);

        // Status: authenticated
        assert_eq!(probe(root.path(), &bin), Ok(()));

        // Transcribe: succeeds and returns trimmed text
        let webm = AudioFormat { ext: "webm", mime: "audio/webm" };
        assert_eq!(transcribe(root.path(), &bin, b"\x1a\x45\xdf\xa3", webm, 10.0), Ok("你好，Zeno！".into()));

        // Every other way it ends
        let fails = |name: &str, body: &str| {
            let bin = root.path().join(name);
            std::fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            platform::set_executable(&bin);
            transcribe(root.path(), &bin, b"1234", webm, 5.0).unwrap_err()
        };
        assert_eq!(fails("auth.sh", "echo denied >&2; exit 3"), Error::Unauthenticated);
        assert_eq!(fails("silent.sh", "exit 1"), Error::Failed(None));
        assert_eq!(fails("empty.sh", "exit 0"), Error::NoOutput);
        let Error::Failed(Some(line)) = fails("key.sh", &format!("echo 'api_key={}' >&2; exit 1", fake_key("SySecretAbcdefghijklmnop"))) else { panic!() };
        assert!(!line.contains(&fake_key("SySecret")), "{line}");
        assert_eq!(transcribe(root.path(), &root.path().join("missing"), b"1234", webm, 5.0), Err(Error::CliMissing));

        let slow_bin = root.path().join("fake-slow.sh");
        std::fs::write(&slow_bin, "#!/bin/sh\nsleep 5\n").unwrap();
        platform::set_executable(&slow_bin);
        assert_eq!(transcribe(root.path(), &slow_bin, b"1234", webm, 0.2), Err(Error::Timeout));
    }
}
