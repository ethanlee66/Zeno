use super::*;
use crate::base::util;

#[test]
fn audio_format_validation() {
    assert_eq!(
        resolve_audio_format("audio/webm;codecs=opus", None, None),
        Some(AudioFormat { ext: "webm", mime: "audio/webm" })
    );
    assert_eq!(
        resolve_audio_format("audio/ogg; codecs=opus", None, None),
        Some(AudioFormat { ext: "ogg", mime: "audio/ogg" })
    );
    assert_eq!(
        resolve_audio_format("audio/x-wav", None, None),
        Some(AudioFormat { ext: "wav", mime: "audio/wav" })
    );
    assert_eq!(
        resolve_audio_format("audio/mp4", None, None),
        Some(AudioFormat { ext: "m4a", mime: "audio/mp4" })
    );
    assert_eq!(
        resolve_audio_format("application/octet-stream", Some("audio/webm;codecs=opus"), None),
        Some(AudioFormat { ext: "webm", mime: "audio/webm" })
    );
    assert_eq!(
        resolve_audio_format("application/octet-stream", None, Some("m4a")),
        Some(AudioFormat { ext: "m4a", mime: "audio/mp4" })
    );
    assert_eq!(resolve_audio_format("application/octet-stream", None, None), None);
    assert_eq!(resolve_audio_format("text/plain", Some("audio/webm"), None), None);
    assert_eq!(resolve_audio_format("video/mp4", None, None), None);
    assert!(is_allowed_upload_content_type("audio/webm;codecs=opus"));
    assert!(is_allowed_upload_content_type("application/octet-stream"));
    assert!(!is_allowed_upload_content_type("multipart/form-data"));
    assert!(!is_allowed_upload_content_type("text/plain"));
}

#[test]
fn demo_mode_safely_disables_voice_without_touching_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let root = demo::prepare(&dir.path().join("demo"), Locale::ZhCn, false).unwrap();

    let (st, v) = status(&root);
    assert_eq!((st, &v["ok"], &v["stt"]["available"], &v["demo"], &v["stt"]["reason_code"]),
        (200, &json!(true), &json!(false), &json!(true), &json!("demo_mode")));

    let (st, v) = transcribe(&root, b"RIFF", "audio/wav", None, None);
    assert_eq!((st, v["code"].as_str()), (503, Some("voice_demo_disabled")));
}

#[test]
fn transcribe_validates_inputs_before_spawning() {
    let root = util::test_root();
    let (st, v) = transcribe(root.path(), &[], "audio/webm", None, None);
    assert_eq!((st, v["code"].as_str()), (400, Some("empty_audio")));

    let too_big = vec![0u8; MAX_AUDIO_BYTES + 1];
    let (st, v) = transcribe(root.path(), &too_big, "audio/webm", None, None);
    assert_eq!((st, v["code"].as_str()), (413, Some("audio_too_large")));

    let (st, v) = transcribe(root.path(), b"1234", "text/plain", None, None);
    assert_eq!((st, v["code"].as_str()), (415, Some("unsupported_audio_format")));
}

#[test]
fn every_gemini_failure_has_its_answer() {
    use gemini::Error;
    let root = util::test_root();
    let code = |(st, v): Http| (st, v["code"].as_str().unwrap().to_string());
    for (error, expected) in [
        (Error::CliMissing, (503, "voice_cli_missing")),
        (Error::Unauthenticated, (503, "voice_unauthenticated")),
        (Error::Timeout, (408, "voice_timeout")),
        (Error::TempDir, (500, "voice_temp_failed")),
        (Error::TempFile, (500, "voice_temp_failed")),
        (Error::Failed(None), (502, "voice_transcribe_failed")),
        (Error::NoOutput, (502, "voice_transcribe_failed")),
    ] {
        assert_eq!(code(transcribe_err(root.path(), error)), (expected.0, expected.1.to_string()));
    }
    assert_eq!(transcribe_err(root.path(), Error::Failed(Some("quota exceeded".into()))).1["error"], "quota exceeded");
}

#[cfg(unix)]
mod engines {
    use super::*;
    use crate::{
        base::testkit::write_exec_script,
        engines::voice::apple::tests::{NOT_INSTALLED, OLD_MACOS, READY, no_download, wait, write_helper},
    };
    use std::{fs, sync::atomic::{AtomicBool, Ordering}};

    /// Both engines as scripts in a data root. Each writes its commands to a log.
    struct Rig { root: tempfile::TempDir, preparing: &'static AtomicBool, local_first: bool, gemini: bool }
    impl Rig {
        fn new(status: &str, transcribe: &str) -> Self {
            let root = util::test_root();
            util::write_json(&root.path().join("config/runtime.json"), &json!({"locale": "zh-CN"})).unwrap();
            let rig = Self { root, preparing: no_download(), local_first: true, gemini: true };
            rig.speech(status, transcribe);
            rig.cloud("printf '云端\\n' > \"$out\"");
            rig
        }
        fn path(&self) -> &Path { self.root.path() }
        fn speech(&self, status: &str, transcribe: &str) {
            write_helper(self.path(), status, transcribe);
        }
        fn cloud(&self, transcribe: &str) {
            write_exec_script(self.path(), "gemini", &format!(
                "#!/bin/sh\necho \"$1\" >> \"$(dirname \"$0\")/gemini.log\"\nif [ \"$1\" = whoami ]; then echo '{{\"credentials\":{{\"api-key\":{{\"source\":\"env\"}}}}}}'; exit 0; fi\n\
                 while [ $# -gt 0 ]; do [ \"$1\" = --out ] && out=\"$2\"; shift; done\n{transcribe}\n"));
        }
        fn with<T>(&self, f: impl FnOnce(&Engines) -> T) -> T {
            let gemini = || self.gemini.then(|| self.path().join("gemini"));
            f(&Engines { speech: apple::Speech { bin: self.path().join("speech"), preparing: self.preparing }, gemini: &gemini, local_first: self.local_first })
        }
        fn transcribe(&self, content_type: &str) -> Http { self.with(|e| transcribe_with(e, self.path(), b"audio", content_type, None, None)) }
        fn status(&self) -> Value { self.with(|e| status_with(e, self.path())).1 }
        fn log(&self, name: &str) -> String { fs::read_to_string(self.path().join(name)).unwrap_or_default() }
    }

    #[test]
    fn this_mac_transcribes_first_and_silence_is_an_answer() {
        let rig = Rig::new(READY, r#"[ -s "$3" ] && echo '{"text":" 你好 "}'"#);
        for (ct, ext) in [("audio/mp4", "m4a"), ("audio/ogg;codecs=opus", "ogg"), ("audio/wav", "wav")] {
            assert_eq!(rig.transcribe(ct), (200, json!({"ok": true, "text": "你好", "provider": "apple"})));
            let log = rig.log("speech.log");
            let last = log.lines().last().unwrap();
            assert!(last.starts_with("transcribe zh-CN ") && last.ends_with(&format!("input.{ext}")), "{last}");
            assert!(!Path::new(last.rsplit(' ').next().unwrap()).exists(), "the recording is deleted");
        }
        rig.speech(READY, r#"echo '{"text":""}'"#);
        assert_eq!(rig.transcribe("audio/mp4"), (200, json!({"ok": true, "text": "", "provider": "apple"})));
        assert_eq!(rig.log("gemini.log"), "");
    }

    #[test]
    fn gemini_takes_over_and_says_so_whatever_the_reason() {
        let cloud = |flag: bool| { let mut v = json!({"ok": true, "text": "云端", "provider": "gemini-api"}); if flag { v["cloud_fallback"] = json!(true); } (200, v) };
        let mut rig = Rig::new(READY, "echo broken >&2; exit 1");
        assert_eq!(rig.transcribe("audio/mp4"), cloud(true));
        // The code a helper gets that ran out of time.
        rig.speech(READY, "exit 124");
        assert_eq!(rig.transcribe("audio/mp4"), cloud(true));
        // webm: the helper is only asked whether it works here.
        fs::remove_file(rig.path().join("speech.log")).unwrap();
        assert_eq!(rig.transcribe("audio/webm;codecs=opus"), cloud(true));
        assert_eq!(rig.log("speech.log"), "status\n");
        for code in [2, 3] {
            rig.speech(OLD_MACOS, &format!("exit {code}"));
            assert_eq!((rig.transcribe("audio/mp4"), rig.transcribe("audio/webm")), (cloud(true), cloud(true)));
        }
        fs::remove_file(rig.path().join("speech")).unwrap();
        assert_eq!((rig.transcribe("audio/mp4"), rig.transcribe("audio/webm")), (cloud(true), cloud(true)));

        // The other order: gemini-api first, this Mac when that fails.
        rig.local_first = false;
        rig.speech(READY, r#"echo '{"text":"本机"}'"#);
        assert_eq!(rig.transcribe("audio/mp4"), cloud(false));
        rig.speech(OLD_MACOS, "exit 3");
        assert_eq!(rig.transcribe("audio/mp4"), cloud(false));
        rig.speech(READY, r#"echo '{"text":"本机"}'"#);
        rig.cloud("exit 1");
        assert_eq!(rig.transcribe("audio/mp4"), (200, json!({"ok": true, "text": "本机", "provider": "apple"})));
    }

    #[test]
    fn while_the_language_is_missing_gemini_answers_or_the_error_says_why() {
        let mut rig = Rig::new(NOT_INSTALLED, "exit 4");
        let (st, v) = rig.transcribe("audio/mp4");
        assert_eq!((st, &v["provider"], &v["cloud_fallback"]), (200, &json!("gemini-api"), &json!(true)));
        rig.gemini = false;
        let (st, v) = rig.transcribe("audio/mp4");
        assert_eq!((st, &v["code"]), (503, &json!("voice_language_preparing")));
        wait("the download ends before its folder is deleted", || !rig.preparing.load(Ordering::SeqCst));
    }

    #[test]
    fn the_error_names_the_engine_that_can_be_fixed() {
        let mut rig = Rig::new(READY, "exit 1");
        let code = |rig: &Rig, ct: &str| { let (st, v) = rig.transcribe(ct); (st, v["code"].as_str().unwrap().to_string()) };
        rig.cloud("exit 1");
        assert_eq!(rig.transcribe("audio/mp4").1["error"], "语音转写失败。", "gemini-api is set up, so its error counts");
        rig.cloud("exit 3");
        assert_eq!(code(&rig, "audio/mp4"), (502, "voice_transcribe_failed".into()));
        rig.gemini = false;
        for ct in ["audio/mp4", "audio/webm"] {
            assert_eq!(code(&rig, ct), (502, "voice_transcribe_failed".into()));
            assert!(!rig.transcribe(ct).1.to_string().contains("gemini-api"));
        }
        rig.speech(OLD_MACOS, "exit 3");
        assert_eq!(code(&rig, "audio/mp4"), (503, "voice_cli_missing".into()));
        rig.gemini = true;
        assert_eq!(code(&rig, "audio/mp4"), (503, "voice_unauthenticated".into()));
    }

    #[test]
    fn status_names_the_engine_used_first_and_downloads_nothing() {
        let mut rig = Rig::new(READY, "exit 1");
        let v = rig.status();
        assert_eq!(v, json!({"ok": true, "max_audio_bytes": MAX_AUDIO_BYTES, "stt": {"available": true, "provider": "apple"}}));
        assert_eq!(rig.log("gemini.log"), "", "not asked while this Mac is ready");
        rig.local_first = false;
        assert_eq!(rig.status()["stt"], json!({"available": true, "provider": "gemini-api"}));
        rig.local_first = true;
        for status in [NOT_INSTALLED, OLD_MACOS] {
            rig.speech(status, "exit 1");
            assert_eq!(rig.status()["stt"], json!({"available": true, "provider": "gemini-api"}));
        }

        rig.gemini = false;
        let v = rig.status();
        assert_eq!((&v["stt"]["available"], &v["stt"]["reason_code"]), (&json!(false), &json!("cli_not_found")));
        for status in [READY, NOT_INSTALLED] {
            rig.speech(status, "exit 1");
            assert_eq!(rig.status()["stt"], json!({"available": true, "provider": "apple"}));
        }
        assert!(rig.log("speech.log").lines().all(|l| l == "status"));
    }

    #[test]
    fn demo_mode_asks_neither_engine() {
        let rig = Rig::new(READY, r#"echo '{"text":"x"}'"#);
        let demo = demo::prepare(&rig.path().join("demo"), Locale::ZhCn, false).unwrap();
        let (st, v) = rig.with(|e| status_with(e, &demo));
        assert_eq!((st, &v["demo"], &v["stt"]["available"], &v["stt"]["reason_code"]), (200, &json!(true), &json!(false), &json!("demo_mode")));
        assert_eq!(rig.with(|e| transcribe_with(e, &demo, b"audio", "audio/mp4", None, None)).1["code"], "voice_demo_disabled");
        assert_eq!((rig.log("speech.log"), rig.log("gemini.log")), (String::new(), String::new()));
    }
}
