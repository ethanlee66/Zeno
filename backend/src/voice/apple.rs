//! Speech-to-text on this Mac through the `zeno-speech` helper (macOS 26 or later).
//! Audio and transcripts are never logged.
use super::AudioFormat;
use crate::{events, i18n::Locale, runtime, util};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) const PROVIDER: &str = "apple";
const STATUS_TIMEOUT_SECS: f64 = 8.0;
/// Five minutes of audio take about 3 s, so a helper that needs longer than this hangs.
const TRANSCRIBE_TIMEOUT_SECS: f64 = 20.0;
/// Downloads the language.
const PREPARE_TIMEOUT_SECS: f64 = 600.0;
/// Exit codes of the helper.
const EXIT_UNSUPPORTED_LOCALE: i32 = 2;
const EXIT_UNAVAILABLE: i32 = 3;
const EXIT_NOT_INSTALLED: i32 = 4;

static PREPARING: AtomicBool = AtomicBool::new(false);

/// `ZENO_SPEECH_BIN`, else sibling `zeno-speech` next to the running binary, else the helper in the code dir.
fn helper_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ZENO_SPEECH_BIN").filter(|v| !v.is_empty()).map(PathBuf::from) {
        return p;
    }
    if let Some(sibling) = runtime::exe_dir().map(|d| d.join("zeno-speech")).filter(|p| p.is_file()) {
        return sibling;
    }
    runtime::code_dir().join("desktop/native/bin/zeno-speech")
}

fn language(root: &Path) -> &'static str {
    match runtime::locale(root) {
        Locale::ZhCn => "zh-CN",
        Locale::En => "en-US",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Ready,
    /// The first transcription starts the download.
    NotInstalled,
    Unavailable,
}

/// Why the recording was not transcribed on this Mac.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// No helper, an older macOS, or a language it does not know.
    Unavailable,
    NotInstalled,
    Format,
    Failed,
}

pub(super) struct Speech {
    pub bin: PathBuf,
    /// One language download at a time.
    pub preparing: &'static AtomicBool,
}

impl Speech {
    pub fn installed() -> Self {
        Self { bin: helper_path(), preparing: &PREPARING }
    }

    fn run(&self, root: &Path, args: &[&str], seconds: f64) -> runtime::Output {
        let argv: Vec<String> = std::iter::once(self.bin.to_string_lossy().into_owned()).chain(args.iter().map(|a| (*a).into())).collect();
        runtime::run(root, &argv, seconds, None, None)
    }

    pub fn state(&self, root: &Path) -> State {
        if !self.bin.is_file() { return State::Unavailable; }
        let out = self.run(root, &["status"], STATUS_TIMEOUT_SECS);
        let doc: Value = serde_json::from_str(out.stdout.trim()).unwrap_or_default();
        let lists = |key: &str| doc[key].as_array().is_some_and(|l| l.iter().any(|v| v == language(root)));
        if out.code != 0 || doc["available"] != true { State::Unavailable }
        else if lists("installed") { State::Ready }
        else if lists("supported") { State::NotInstalled }
        else { State::Unavailable }
    }

    pub fn transcribe(&self, root: &Path, bytes: &[u8], fmt: AudioFormat) -> Result<String, Refusal> {
        // macOS cannot open webm.
        if fmt.ext == "webm" { return Err(if self.state(root) == State::Unavailable { Refusal::Unavailable } else { Refusal::Format }); }
        if !self.bin.is_file() { return Err(Refusal::Unavailable); }
        let tmp = tempfile::Builder::new().prefix("zeno-voice-stt-").tempdir().map_err(|_| Refusal::Failed)?;
        let file = tmp.path().join(format!("input.{}", fmt.ext));
        std::fs::write(&file, bytes).map_err(|_| Refusal::Failed)?;
        let out = self.run(root, &["transcribe", language(root), &file.to_string_lossy()], TRANSCRIBE_TIMEOUT_SECS);
        match out.code {
            0 => serde_json::from_str::<Value>(out.stdout.trim()).ok()
                .and_then(|v| Some(v["text"].as_str()?.trim().to_string())).ok_or(Refusal::Failed),
            127 | EXIT_UNAVAILABLE | EXIT_UNSUPPORTED_LOCALE => Err(Refusal::Unavailable),
            EXIT_NOT_INSTALLED => { self.prepare(root); Err(Refusal::NotInstalled) }
            _ => Err(Refusal::Failed),
        }
    }

    /// Downloads the language in the background; a later recording tries again if that fails.
    fn prepare(&self, root: &Path) {
        if self.preparing.swap(true, Ordering::SeqCst) { return; }
        let (root, preparing) = (root.to_path_buf(), self.preparing);
        let argv = [self.bin.to_string_lossy().into_owned(), "prepare".into(), language(&root).into()];
        std::thread::spawn(move || {
            let out = runtime::run(&root, &argv, PREPARE_TIMEOUT_SECS, None, None);
            if out.code != 0 {
                events::log_error(&root, &format!("speech language download failed (exit {}): {}", out.code, util::clip(out.stderr.trim(), 200)));
            }
            preparing.store(false, Ordering::SeqCst);
        });
    }
}

#[cfg(all(test, unix))]
pub(super) mod tests {
    use super::*;
    use crate::testkit::write_exec_script;
    use serde_json::json;
    use std::{fs, time::{Duration, Instant}};

    pub const READY: &str = r#"{"available":true,"installed":["en-US","zh-CN"],"supported":["en-US","zh-CN"]}"#;
    pub const NOT_INSTALLED: &str = r#"{"available":true,"installed":["ja-JP"],"supported":["en-US","zh-CN","ja-JP"]}"#;
    pub const OLD_MACOS: &str = r#"{"available":false,"installed":[],"supported":[]}"#;

    /// A helper script in `dir`. It writes its commands to `speech.log`, and `prepare` waits while the file `hold` exists.
    pub fn write_helper(dir: &Path, status: &str, transcribe: &str) {
        write_exec_script(dir, "speech", &format!(
            "#!/bin/sh\nd=$(dirname \"$0\")\necho \"$@\" >> \"$d/speech.log\"\ncase \"$1\" in\nstatus) echo '{status}';;\n\
             prepare) while [ -e \"$d/hold\" ]; do sleep 0.02; done; exit 1;;\ntranscribe) {transcribe};;\nesac\n"));
    }
    pub fn no_download() -> &'static AtomicBool { Box::leak(Box::new(AtomicBool::new(false))) }
    fn helper(dir: &Path) -> Speech { Speech { bin: dir.join("speech"), preparing: no_download() } }
    fn log(dir: &Path) -> String { fs::read_to_string(dir.join("speech.log")).unwrap_or_default() }
    pub fn wait(what: &str, ok: impl Fn() -> bool) {
        let start = Instant::now();
        while !ok() { assert!(start.elapsed() < Duration::from_secs(20), "{what}"); std::thread::sleep(Duration::from_millis(10)); }
    }
    fn root() -> tempfile::TempDir {
        let root = util::test_root();
        util::write_json(&root.path().join("config/runtime.json"), &json!({"locale": "zh-CN"})).unwrap();
        root
    }
    const M4A: AudioFormat = AudioFormat { ext: "m4a", mime: "audio/mp4" };
    const WEBM: AudioFormat = AudioFormat { ext: "webm", mime: "audio/webm" };

    #[test]
    fn every_exit_of_the_helper_has_its_refusal() {
        let root = root();
        let r = root.path();
        let speech = helper(r);
        assert_eq!((speech.state(r), speech.transcribe(r, b"a", M4A), speech.transcribe(r, b"a", WEBM)),
            (State::Unavailable, Err(Refusal::Unavailable), Err(Refusal::Unavailable)));
        for (exit, why) in [
            ("exit 1", Refusal::Failed), ("exit 124", Refusal::Failed), ("echo 'not json'", Refusal::Failed),
            ("exit 2", Refusal::Unavailable), ("exit 3", Refusal::Unavailable), ("exit 127", Refusal::Unavailable),
        ] {
            write_helper(r, READY, exit);
            assert_eq!((speech.state(r), speech.transcribe(r, b"a", M4A)), (State::Ready, Err(why)), "{exit}");
        }
        assert_eq!(speech.transcribe(r, b"a", WEBM), Err(Refusal::Format));
        write_helper(r, OLD_MACOS, "exit 3");
        assert_eq!((speech.state(r), speech.transcribe(r, b"a", WEBM)), (State::Unavailable, Err(Refusal::Unavailable)));
    }

    #[test]
    fn a_missing_language_is_downloaded_once_at_a_time() {
        let root = root();
        let r = root.path();
        write_helper(r, NOT_INSTALLED, "exit 4");
        let (speech, hold) = (helper(r), r.join("hold"));
        fs::write(&hold, "").unwrap();
        assert_eq!(speech.state(r), State::NotInstalled);
        for _ in 0..3 { assert_eq!(speech.transcribe(r, b"a", M4A), Err(Refusal::NotInstalled)); }
        let prepares = || log(r).lines().filter(|l| *l == "prepare zh-CN").count();
        wait("the download starts", || prepares() == 1);
        fs::remove_file(&hold).unwrap();
        wait("the download ends", || !speech.preparing.load(Ordering::SeqCst));
        assert_eq!(prepares(), 1);
        speech.transcribe(r, b"a", M4A).unwrap_err();
        wait("a failed download is tried again", || prepares() == 2);
        wait("the second download ends", || !speech.preparing.load(Ordering::SeqCst));
    }
}
