//! Whether Tailscale on this computer is ready to carry remote access. Only two read-only commands are ever run, and
//! their output holds account data (emails, peers, login URLs): nothing but the fields built here leaves this file.
use super::config;
use crate::{http::Http, platform, runtime, util::{Result, s}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

const TIMEOUT_SECONDS: f64 = 5.0;
/// Where the desktop app keeps its CLI when it is not on PATH.
const APP_CLI: Option<&str> = if cfg!(target_os = "macos") { Some("/Applications/Tailscale.app/Contents/MacOS/Tailscale") }
    else if cfg!(windows) { Some(r"C:\Program Files\Tailscale\tailscale.exe") } else { None };

struct Cli { program: PathBuf, on_path: bool }

/// The one on PATH and the one of the desktop app. Both can be installed, each talking to a daemon of its own.
fn find_clis(dirs: &[PathBuf], app: Option<&Path>) -> Vec<Cli> {
    let on_path = platform::resolve_in_dirs("tailscale", dirs).map(|program| Cli { program, on_path: true });
    let in_app = app.filter(|p| platform::is_executable(p)).map(|p| Cli { program: p.into(), on_path: false });
    on_path.into_iter().chain(in_app).collect()
}

/// The parsed stdout of a read-only command; `None` when it failed, timed out or printed something else.
fn query(root: &Path, cli: &Cli, args: &[&str]) -> Option<Value> {
    let mut argv = vec![cli.program.to_string_lossy().into_owned()];
    argv.extend(runtime::strings(args));
    // Without this the macOS app binary may open its window instead of acting as the CLI.
    let env = BTreeMap::from([("TAILSCALE_BE_CLI".to_string(), "1".to_string())]);
    let out = runtime::run_with_env(root, &argv, TIMEOUT_SECONDS, None, None, &env, &[]);
    if out.code != 0 { return None; }
    serde_json::from_str(&out.stdout).ok()
}

/// `status --json` → state and this computer's name in the tailnet.
fn parse_status(v: &Value) -> (&'static str, Option<String>) {
    let state = match v["BackendState"].as_str() { Some("Running") => "running", Some("NeedsLogin" | "NeedsMachineAuth") => "needs_login", _ => "stopped" };
    let host = s(&v["Self"]["DNSName"]).trim().trim_end_matches('.').to_ascii_lowercase();
    (state, (!host.is_empty()).then_some(host))
}

/// `serve status --json` → (`https://<host>/` reaches the remote port, it is also open to the public internet).
fn parse_serve(v: &Value, host: &str, port: u16) -> (bool, bool) {
    let site = format!("{host}:443");
    let serves = |c: &Value| c["Web"][&site]["Handlers"]["/"]["Proxy"].as_str().and_then(|p| reqwest::Url::parse(p).ok())
        .is_some_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost")) && u.port_or_known_default() == Some(port) && u.path() == "/");
    // `serve` / `funnel` without `--bg` keep their settings per session under `Foreground`.
    let configs = || std::iter::once(v).chain(v["Foreground"].as_object().into_iter().flat_map(|m| m.values()));
    (configs().any(serves), configs().any(|c| c["AllowFunnel"][&site] == true))
}

/// What the owner pastes into a terminal (PowerShell on Windows, which needs `&` before a quoted program).
fn serve_command(cli: Option<&Cli>, port: u16, windows: bool) -> String {
    let program = match cli.filter(|c| !c.on_path).map(|c| c.program.to_string_lossy()) {
        None => "tailscale".into(),
        Some(p) if !p.contains(' ') => p.into_owned(),
        Some(p) => format!("{}\"{p}\"", if windows { "& " } else { "" }),
    };
    format!("{program} serve --bg {port}")
}

/// The CLI whose daemon is furthest along, with its state and host; the first one wins a tie.
fn best<'a>(root: &Path, clis: &'a [Cli]) -> Option<(&'a Cli, &'static str, Option<String>)> {
    let mut found: Option<(&Cli, &'static str, Option<String>)> = None;
    let rank = |state: &str| match state { "running" => 2, "needs_login" => 1, _ => 0 };
    for cli in clis {
        let (state, host) = query(root, cli, &["status", "--json"]).map_or(("stopped", None), |v| parse_status(&v));
        if found.as_ref().is_none_or(|f| rank(state) > rank(f.1)) { found = Some((cli, state, host)); }
        if state == "running" { break; }
    }
    found
}

fn probe(root: &Path, clis: &[Cli]) -> Value {
    // The raw settings: the port matters before remote access is switched on.
    let port = config::read_raw(root).unwrap_or_default().port;
    let (cli, state, host) = best(root, clis).map_or((None, "not_installed", None), |(c, state, host)| (Some(c), state, host));
    let (serving, funnel) = match (cli, &host) {
        (Some(c), Some(h)) if state == "running" => query(root, c, &["serve", "status", "--json"]).map_or((false, false), |v| parse_serve(&v, h, port)),
        _ => (false, false),
    };
    let mut out = json!({"ok": true, "state": state, "serving": serving, "funnel": funnel, "serve_command": serve_command(cli, port, cfg!(windows))});
    if let Some(h) = host { out["host"] = json!(h); }
    out
}

/// `GET /api/remote/tailscale`, console port only.
pub fn status_api(root: &Path) -> Result<Http> {
    Ok((200, probe(root, &find_clis(&runtime::cli_search_paths(root), APP_CLI.map(Path::new)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

    #[test]
    fn status_maps_to_the_four_states_and_a_plain_host() {
        for (v, want) in [
            (json!({"BackendState": "Running", "Self": {"DNSName": "PC.tailnet.ts.net."}}), ("running", Some("pc.tailnet.ts.net"))),
            (json!({"BackendState": "NeedsLogin", "Self": {"DNSName": ""}, "CertDomains": null}), ("needs_login", None)),
            (json!({"BackendState": "NeedsMachineAuth", "Self": null}), ("needs_login", None)),
            (json!({"BackendState": "Stopped", "Self": {"DNSName": "pc.tailnet.ts.net."}}), ("stopped", Some("pc.tailnet.ts.net"))),
            (json!({"BackendState": "Starting"}), ("stopped", None)), (json!([]), ("stopped", None)), (Value::Null, ("stopped", None)),
        ] {
            let (state, host) = parse_status(&v);
            assert_eq!((state, host.as_deref()), want, "{v}");
        }
    }

    #[test]
    fn serving_needs_the_root_of_this_host_on_the_configured_port() {
        let host = "pc.tailnet.ts.net";
        let serve = |site: &str, at: &str, proxy: &str| parse_serve(&json!({"TCP": {"443": {"HTTPS": true}}, "Web": {site: {"Handlers": {at: {"Proxy": proxy}}}}}), host, 3723);
        for proxy in ["http://127.0.0.1:3723", "http://localhost:3723", "http://127.0.0.1:3723/"] { assert_eq!(serve("pc.tailnet.ts.net:443", "/", proxy), (true, false), "{proxy}"); }
        for (site, at, proxy) in [
            ("pc.tailnet.ts.net:443", "/", "http://127.0.0.1:3721"), ("pc.tailnet.ts.net:443", "/", "https://127.0.0.1:3723"), ("pc.tailnet.ts.net:443", "/", "http://192.168.1.2:3723"),
            ("pc.tailnet.ts.net:443", "/", "http://127.0.0.1:3723/x"), ("pc.tailnet.ts.net:443", "/", "3723"), ("pc.tailnet.ts.net:443", "/zeno", "http://127.0.0.1:3723"),
            ("pc.tailnet.ts.net:8443", "/", "http://127.0.0.1:3723"), ("other.tailnet.ts.net:443", "/", "http://127.0.0.1:3723"),
        ] { assert_eq!(serve(site, at, proxy), (false, false), "{site} {at} {proxy}"); }
        for v in [json!({}), Value::Null, json!([]), json!({"Web": null, "AllowFunnel": {"pc.tailnet.ts.net:443": false, "pc.tailnet.ts.net:8443": true}})] { assert_eq!(parse_serve(&v, host, 3723), (false, false), "{v}"); }
        assert_eq!(parse_serve(&json!({"AllowFunnel": {"pc.tailnet.ts.net:443": true}}), host, 3723), (false, true));
        // A session started without `--bg`.
        let session = json!({"Web": {"pc.tailnet.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3723"}}}}, "AllowFunnel": {"pc.tailnet.ts.net:443": true}});
        assert_eq!(parse_serve(&json!({"Foreground": {"abc": session}}), host, 3723), (true, true));
    }

    #[test]
    fn the_command_can_be_pasted_as_is() {
        let cli = |p: &str, on_path| Cli { program: p.into(), on_path };
        let app = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
        assert_eq!(serve_command(None, 3723, false), "tailscale serve --bg 3723");
        assert_eq!(serve_command(Some(&cli("/opt/my bin/tailscale", true)), 3724, false), "tailscale serve --bg 3724");
        assert_eq!(serve_command(Some(&cli(app, false)), 3723, false), format!("{app} serve --bg 3723"));
        assert_eq!(serve_command(Some(&cli("/my apps/Tailscale", false)), 3723, false), "\"/my apps/Tailscale\" serve --bg 3723");
        assert_eq!(serve_command(Some(&cli(r"C:\Program Files\Tailscale\tailscale.exe", false)), 3723, true), r#"& "C:\Program Files\Tailscale\tailscale.exe" serve --bg 3723"#);
    }

    #[test]
    fn a_computer_without_tailscale_still_gets_the_command() {
        let root = util::test_root();
        let r = root.path();
        assert!(find_clis(&[r.into()], None).is_empty() && find_clis(&[r.into()], Some(&r.join("missing"))).is_empty());
        // Remote access is off and has no host yet; the stored port counts all the same.
        util::write_json(&config::path(r), &json!({"enabled": false, "port": 4000})).unwrap();
        assert_eq!(probe(r, &[]), json!({"ok": true, "state": "not_installed", "serving": false, "funnel": false, "serve_command": "tailscale serve --bg 4000"}));
        std::fs::write(config::path(r), "{").unwrap();
        assert_eq!(probe(r, &[])["serve_command"], "tailscale serve --bg 3723");
    }

    #[cfg(unix)]
    #[test]
    fn only_read_only_commands_run_and_account_data_stays_inside() {
        let root = util::test_root();
        let (r, log) = (root.path(), root.path().join("calls.log"));
        let bin = r.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("tailscale");
        let fake = |status: &str, code: i32| {
            std::fs::write(&script, format!("#!/bin/sh\necho \"$TAILSCALE_BE_CLI $*\" >> '{}'\ncase \"$1\" in\n  status) echo '{status}'; echo 'MARKER' >&2; exit {code} ;;\n  serve) echo '{}' ;;\nesac\n", log.display(),
                r#"{"Web":{"pc.tailnet.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3723"}}}},"AllowFunnel":{"pc.tailnet.ts.net:443":true}}"#)).unwrap();
            platform::set_executable(&script);
            let _ = std::fs::remove_file(&log);
            (probe(r, &find_clis(std::slice::from_ref(&bin), None)), util::read_text(&log).unwrap())
        };
        let (v, calls) = fake(r#"{"BackendState":"Running","AuthURL":"MARKER","Self":{"DNSName":"pc.tailnet.ts.net."},"User":{"1":{"LoginName":"MARKER"}}}"#, 0);
        assert_eq!(v, json!({"ok": true, "state": "running", "host": "pc.tailnet.ts.net", "serving": true, "funnel": true, "serve_command": "tailscale serve --bg 3723"}));
        assert_eq!(calls, "1 status --json\n1 serve status --json\n");
        // Signed out, failing or talking nonsense: serve is not asked.
        for (status, code, state) in [(r#"{"BackendState":"NeedsLogin","AuthURL":"MARKER","Self":{"DNSName":""}}"#, 0, "needs_login"), (r#"{"BackendState":"Running"}"#, 1, "stopped"), ("MARKER", 0, "stopped")] {
            let (v, calls) = fake(status, code);
            assert_eq!(v, json!({"ok": true, "state": state, "serving": false, "funnel": false, "serve_command": "tailscale serve --bg 3723"}), "{status}");
            assert_eq!(calls, "1 status --json\n");
        }
    }

    #[cfg(unix)]
    #[test]
    fn with_two_installs_the_one_that_is_connected_counts() {
        let root = util::test_root();
        let (r, bin) = (root.path(), root.path().join("bin"));
        std::fs::create_dir_all(&bin).unwrap();
        let (path_cli, app_cli) = (bin.join("tailscale"), r.join("Tailscale"));
        let set = |script: &Path, state: &str, host: &str| {
            std::fs::write(script, format!("#!/bin/sh\n[ \"$1\" = status ] && echo '{}' || echo '{{}}'\n", json!({"BackendState": state, "Self": {"DNSName": host}}))).unwrap();
            platform::set_executable(script);
        };
        let ask = || { let v = probe(r, &find_clis(std::slice::from_ref(&bin), Some(&app_cli))); (s(&v["state"]), s(&v["host"]), s(&v["serve_command"])) };
        let app_command = format!("{} serve --bg 3723", app_cli.display());
        for (on_path, in_app, want) in [
            (("Stopped", ""), ("Running", "app.ts.net."), ("running", "app.ts.net", app_command.as_str())),
            (("Running", "path.ts.net."), ("Stopped", ""), ("running", "path.ts.net", "tailscale serve --bg 3723")),
            (("Stopped", ""), ("NeedsLogin", ""), ("needs_login", "", app_command.as_str())),
            (("NeedsLogin", ""), ("NeedsLogin", ""), ("needs_login", "", "tailscale serve --bg 3723")),
        ] {
            set(&path_cli, on_path.0, on_path.1);
            set(&app_cli, in_app.0, in_app.1);
            assert_eq!(ask(), (want.0.into(), want.1.into(), want.2.into()));
        }
    }
}
