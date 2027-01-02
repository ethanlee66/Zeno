//! Gets an engine ready for someone who has never opened a terminal: runs the vendor's own installer, then the CLI's own
//! sign-in, which opens the browser. What runs is fixed here; a request only names the engine.
use crate::{
    base::{http::{Http, error}, runtime::{self, Output, RunControl}, util::{self, Result, s}},
    engines::brain::providers::{STRIPPED_ENV, cli_env, resolve_binary},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap, path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, MutexGuard, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

/// These programs are 100 MB and more, and the connection may be slow: the owner can cancel at any time.
const INSTALL_SECONDS: f64 = 3600.0;
const SIGN_IN_SECONDS: f64 = 900.0;
const STATUS_SECONDS: f64 = 15.0;
const STATUS_TTL: Duration = Duration::from_secs(20);

#[derive(Clone)]
struct Engine {
    id: &'static str,
    binary: &'static str,
    install: Vec<String>,
    sign_in: &'static [&'static str],
    /// Exits with 0 when signed in and with 1 when not.
    status: &'static [&'static str],
}

/// The vendor's documented one-line install. The script is complete before any of it runs.
#[cfg(not(windows))]
fn installer(shell: &str, url: &str) -> Vec<String> {
    const RUN: &str = r#"script=$(curl -fsSL --proto '=https' --connect-timeout 30 --retry 2 "$1") && printf '%s\n' "$script" | "$2""#;
    runtime::strings(&["/bin/sh", "-c", RUN, "zeno", &format!("{url}.sh"), shell])
}

#[cfg(windows)]
fn installer(_shell: &str, url: &str) -> Vec<String> {
    let run = format!("$ProgressPreference='SilentlyContinue'; [Net.ServicePointManager]::SecurityProtocol = 'Tls12'; irm '{url}.ps1' | iex");
    runtime::strings(&["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &run])
}

fn engines() -> Vec<Engine> {
    vec![
        Engine { id: "claude", binary: "claude", install: installer("bash", "https://claude.ai/install"), sign_in: &["auth", "login"], status: &["auth", "status"] },
        Engine { id: "codex", binary: "codex", install: installer("sh", "https://chatgpt.com/codex/install"), sign_in: &["login"], status: &["login", "status"] },
        Engine { id: "agy", binary: "agy", install: installer("bash", "https://antigravity.google/cli/install"), sign_in: &["login"], status: &["login", "--status"] },
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase { Installing, SigningIn }

#[derive(Clone, PartialEq, Eq, Debug)]
struct Failure { phase: Phase, detail: String }

#[derive(Clone, Default)]
struct Entry {
    running: Option<Phase>,
    cancel: Arc<AtomicBool>,
    failure: Option<Failure>,
    signed_in: Option<(Instant, Option<bool>)>,
}

type Key = (PathBuf, &'static str);
static ENTRIES: LazyLock<Mutex<HashMap<Key, Entry>>> = LazyLock::new(Mutex::default);

fn entries() -> MutexGuard<'static, HashMap<Key, Entry>> { ENTRIES.lock().unwrap_or_else(|e| e.into_inner()) }
fn key(root: &Path, engine: &Engine) -> Key { (root.to_path_buf(), engine.id) }

fn phase_id(phase: Phase) -> &'static str {
    match phase { Phase::Installing => "installing", Phase::SigningIn => "signing_in" }
}

fn run(root: &Path, args: &[String], seconds: f64, cancel: &AtomicBool) -> Output {
    let mut env = cli_env(root);
    env.insert("CODEX_NON_INTERACTIVE".into(), "1".into());
    let ctl = RunControl { cancel: Some(&|| cancel.load(Ordering::Relaxed)), ..Default::default() };
    runtime::run_controlled(root, args, seconds, Some(&util::expand("~")), None, &env, STRIPPED_ENV, &ctl)
}

fn run_cli(root: &Path, binary: &Path, args: &[&str], seconds: f64, cancel: &AtomicBool) -> Output {
    let mut argv = vec![binary.to_string_lossy().into_owned()];
    argv.extend(runtime::strings(args));
    run(root, &argv, seconds, cancel)
}

/// `None`: this version of the CLI cannot say (exit != 0/1 or older CLI without the status subcommand).
fn interpret_status_output(out: &Output) -> Option<bool> {
    match out.code {
        0 => Some(true),
        1 => {
            let low = format!("{}\n{}", out.stderr, out.stdout).to_ascii_lowercase();
            let unsupported = ["unknown command", "unknown subcommand", "unknown flag", "unrecognized", "flag provided but not defined"]
                .iter()
                .any(|needle| low.contains(needle));
            if unsupported { None } else { Some(false) }
        }
        _ => None,
    }
}

/// `None`: this version of the CLI cannot say.
fn probe_signed_in(root: &Path, engine: &Engine, binary: &Path, cancel: &AtomicBool) -> Option<bool> {
    let out = run_cli(root, binary, engine.status, STATUS_SECONDS, cancel);
    interpret_status_output(&out)
}

/// The last line a program printed, which is where these say what went wrong.
fn last_words(out: &Output) -> String {
    let line = |text: &str| text.lines().map(str::trim).rfind(|l| !l.is_empty()).map(str::to_string);
    let text = line(&out.stderr).or_else(|| line(&out.stdout)).unwrap_or_else(|| format!("exit code {}", out.code));
    util::redact(&text.chars().filter(|c| !c.is_control()).collect::<String>(), 240)
}

fn connect(root: &Path, engine: &Engine, cancel: &AtomicBool) -> std::result::Result<(), Failure> {
    let fail = |phase, detail| Err(Failure { phase, detail });
    let binary = match resolve_binary(root, engine.binary) {
        Some(found) => found,
        None => {
            let out = run(root, &engine.install, INSTALL_SECONDS, cancel);
            if out.code != 0 { return fail(Phase::Installing, last_words(&out)); }
            let Some(found) = resolve_binary(root, engine.binary) else { return fail(Phase::Installing, last_words(&out)) };
            found
        }
    };
    if cancel.load(Ordering::Relaxed) || probe_signed_in(root, engine, &binary, cancel) == Some(true) || cancel.load(Ordering::Relaxed) { return Ok(()); }
    if let Some(entry) = entries().get_mut(&key(root, engine)) { entry.running = Some(Phase::SigningIn); }
    let out = run_cli(root, &binary, engine.sign_in, SIGN_IN_SECONDS, cancel);
    if out.code == 0 { Ok(()) } else { fail(Phase::SigningIn, last_words(&out)) }
}

fn start(root: &Path, engine: &Engine) {
    let (key, cancel) = (key(root, engine), Arc::new(AtomicBool::new(false)));
    let first = if resolve_binary(root, engine.binary).is_some() { Phase::SigningIn } else { Phase::Installing };
    {
        let mut all = entries();
        if all.get(&key).is_some_and(|e| e.running.is_some()) { return; }
        all.insert(key.clone(), Entry { running: Some(first), cancel: cancel.clone(), ..Default::default() });
    }
    let (root, engine) = (root.to_path_buf(), engine.clone());
    std::thread::spawn(move || {
        let result = connect(&root, &engine, &cancel);
        // Cancelling is the owner's own choice, not a failure.
        let failure = result.err().filter(|_| !cancel.load(Ordering::Relaxed));
        entries().insert(key, Entry { failure, ..Default::default() });
    });
}

fn cancel(root: &Path, engine: &Engine) {
    if let Some(entry) = entries().get(&key(root, engine)) { entry.cancel.store(true, Ordering::Relaxed); }
}

fn describe(root: &Path, engine: &Engine) -> Value {
    let binary = resolve_binary(root, engine.binary);
    let entry = entries().get(&key(root, engine)).cloned().unwrap_or_default();
    let signed_in = match (&binary, entry.running, entry.signed_in) {
        (None, ..) | (_, Some(_), _) => None,
        (_, _, Some((at, known))) if at.elapsed() < STATUS_TTL => known,
        (Some(binary), ..) => {
            let known = probe_signed_in(root, engine, binary, &AtomicBool::new(false));
            // A job that started meanwhile has its own entry; only a finished one takes the answer.
            let mut all = entries();
            let entry = all.entry(key(root, engine)).or_default();
            if entry.running.is_none() { entry.signed_in = Some((Instant::now(), known)); }
            known
        }
    };
    json!({
        "id": engine.id, "installed": binary.is_some(), "signed_in": signed_in, "running": entry.running.map(phase_id),
        "failed": entry.failure.map(|f| json!({"phase": phase_id(f.phase), "detail": f.detail})),
    })
}

fn describe_all(root: &Path, list: &[Engine]) -> Value {
    let engines: Vec<Value> = std::thread::scope(|scope| {
        let handles: Vec<_> = list.iter().map(|e| scope.spawn(move || describe(root, e))).collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    json!({"ok": true, "engines": engines})
}

/// `GET /api/brain/connect`, console port only.
pub fn status_api(root: &Path) -> Result<Http> { Ok((200, describe_all(root, &engines()))) }

/// `POST /api/brain/connect {id, cancel?}`, console port only, after an explicit click. Answers at once with
/// this engine alone (the others may need a slow check); the job goes on.
pub fn connect_api(root: &Path, body: &Value) -> Result<Http> {
    let id = s(&body["id"]);
    let Some(engine) = engines().into_iter().find(|e| e.id == id) else { return Ok(error(400, "unknown engine")) };
    if body["cancel"] == true {
        cancel(root, &engine);
    } else {
        start(root, &engine);
    }
    Ok((200, json!({"ok": true, "engine": describe(root, &engine)})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::base::testkit::write_exec_script;

    /// An engine whose program is missing until its installer has put it on the search path.
    #[cfg(unix)]
    fn engine(root: &Path, install: &str) -> Engine {
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        util::write_json(&root.join("config/runtime.json"), &json!({"extra_path": [bin.to_string_lossy()]})).unwrap();
        let script = write_exec_script(root, "install.sh", &format!("#!/bin/sh\n{install}\n"));
        Engine { id: "codex", binary: "zeno-test-engine", install: vec![script.to_string_lossy().into_owned()], sign_in: &["login"], status: &["login", "status"] }
    }

    /// Writes the engine's program: signed in once `signed-in` exists, which `sign_in` may create.
    #[cfg(unix)]
    fn program(root: &Path, sign_in: &str) {
        let mark = root.join("signed-in");
        write_exec_script(&root.join("bin"), "zeno-test-engine", &format!("#!/bin/sh\nmark='{}'\nif [ \"$2\" = status ]; then [ -f \"$mark\" ]; exit $?; fi\n{sign_in}\n", mark.display()));
    }

    #[cfg(unix)]
    fn wait(root: &Path, engine: &Engine, done: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..600 {
            let now = describe(root, engine);
            if done(&now) { return now; }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("still {}", describe(root, engine));
    }
    #[cfg(unix)]
    fn idle(v: &Value) -> bool { v["running"].is_null() }

    #[cfg(unix)]
    #[test]
    fn installs_then_signs_in_and_a_second_click_does_not_start_another_job() {
        let root = util::test_root();
        let r = root.path();
        let ready = r.join("ready-to-install");
        // The program is prepared aside; the installer only moves it into place.
        program(r, "echo x >> \"$mark.count\"; : > \"$mark\"");
        std::fs::rename(r.join("bin"), r.join("aside")).unwrap();
        let install = format!("wait_until -e '{}'\nmkdir -p '{b}' && cp '{a}'/* '{b}'/", ready.display(), b = r.join("bin").display(), a = r.join("aside").display());
        // Once: writing the installer again would empty it while it is being read.
        let e = engine(r, &install);
        assert_eq!(describe(r, &e), json!({"id": "codex", "installed": false, "signed_in": null, "running": null, "failed": null}));
        start(r, &e);
        start(r, &e);
        assert_eq!(describe(r, &e)["running"], "installing");
        std::fs::write(&ready, "").unwrap();
        let end = wait(r, &e, idle);
        assert_eq!((&end["installed"], &end["failed"], &end["signed_in"]), (&json!(true), &Value::Null, &json!(true)), "{end}");
        assert_eq!(util::read_text(&r.join("signed-in.count")).unwrap().lines().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_download_and_a_refused_sign_in_say_why() {
        let root = util::test_root();
        let r = root.path();
        let e = engine(r, "echo 'Fatal: no connection' >&2; exit 1");
        start(r, &e);
        assert_eq!(wait(r, &e, idle)["failed"], json!({"phase": "installing", "detail": "Fatal: no connection"}));
        // Installed by other means: goes straight to signing in, and a new attempt forgets the old failure.
        program(r, "echo 'access denied' >&2; exit 3");
        start(r, &e);
        let end = wait(r, &e, idle);
        assert_eq!((&end["failed"], &end["signed_in"]), (&json!({"phase": "signing_in", "detail": "access denied"}), &json!(false)));
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_ends_the_job_without_a_failure() {
        let root = util::test_root();
        let r = root.path();
        let e = engine(r, "exit 9");
        program(r, "sleep 60");
        start(r, &e);
        wait(r, &e, |v| v["running"] == "signing_in");
        cancel(r, &e);
        let end = wait(r, &e, idle);
        assert_eq!((&end["failed"], &end["installed"]), (&Value::Null, &json!(true)));
    }

    #[test]
    fn a_request_can_only_name_a_known_engine() {
        let root = util::test_root();
        for id in ["", "opencode", "custom", "../codex"] {
            assert_eq!(connect_api(root.path(), &json!({"id": id, "install": ["/bin/sh"]})).unwrap().0, 400);
        }
        assert!(entries().keys().all(|(r, _)| r != root.path()));
        assert!(engines().iter().all(|e| e.install.iter().any(|a| a.contains("https://"))));
    }

    #[test]
    fn status_probe_treats_unknown_subcommand_as_unknown_not_signed_out() {
        assert_eq!(interpret_status_output(&Output { code: 0, stdout: "Signed in".into(), stderr: String::new() }), Some(true));
        assert_eq!(interpret_status_output(&Output { code: 1, stdout: String::new(), stderr: "Error: not signed in".into() }), Some(false));
        assert_eq!(interpret_status_output(&Output { code: 1, stdout: String::new(), stderr: "Error: unknown command \"login\"".into() }), None);
        assert_eq!(interpret_status_output(&Output { code: 1, stdout: String::new(), stderr: "flag provided but not defined: -status".into() }), None);
        assert_eq!(interpret_status_output(&Output { code: 2, stdout: String::new(), stderr: String::new() }), None);
    }
}
