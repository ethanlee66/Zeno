//! Whether Tailscale on this computer is ready to carry remote access, plus explicit one-click `serve --bg`.
//! CLI output holds account data (emails, peers, login URLs): nothing but the whitelisted fields built here leaves this file.
use super::config;
use crate::{http::Http, i18n, platform, runtime, util::{Result, s}};
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::{IpAddr, Ipv4Addr, Ipv6Addr}, path::{Path, PathBuf}};

const TIMEOUT_SECONDS: f64 = 5.0;
const SERVE_TIMEOUT_SECONDS: f64 = 15.0;
const SERVE_ACTION_PREFIXES: [&str; 3] = ["/f/serve", "/f/https", "/admin/dns"];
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

fn run_cli(root: &Path, cli: &Cli, args: &[&str], timeout_secs: f64) -> runtime::Output {
    let mut argv = vec![cli.program.to_string_lossy().into_owned()];
    argv.extend(runtime::strings(args));
    // Without this the macOS app binary may open its window instead of acting as the CLI.
    let env = BTreeMap::from([("TAILSCALE_BE_CLI".to_string(), "1".to_string())]);
    runtime::run_with_env(root, &argv, timeout_secs, None, None, &env, &[])
}

/// The parsed stdout of a read-only command; `None` when it failed, timed out or printed something else.
fn query(root: &Path, cli: &Cli, args: &[&str]) -> Option<Value> {
    let out = run_cli(root, cli, args, TIMEOUT_SECONDS);
    if out.code != 0 { return None; }
    serde_json::from_str(&out.stdout).ok()
}

/// `status --json` → state and this computer's name in the tailnet.
fn parse_status(v: &Value) -> (&'static str, Option<String>) {
    let state = match v["BackendState"].as_str() { Some("Running") => "running", Some("NeedsLogin" | "NeedsMachineAuth") => "needs_login", _ => "stopped" };
    let host = s(&v["Self"]["DNSName"]).trim().trim_end_matches('.').to_ascii_lowercase();
    (state, (!host.is_empty()).then_some(host))
}

/// Tailscale CGNAT (`100.64.0.0/10`) or Tailscale ULA (`fd7a:115c:a1e0::/48`) only.
pub(super) fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 100 && (64..=127).contains(&b)
        }
        IpAddr::V6(v6) => {
            let [s0, s1, s2, ..] = v6.segments();
            s0 == 0xfd7a && s1 == 0x115c && s2 == 0xa1e0
        }
    }
}

/// Extracts validated Tailnet IPs of `Self` from `status --json`, IPv4 first. Never exposed outside `remote`.
fn parse_self_ips(v: &Value) -> Vec<IpAddr> {
    let mut v4: Vec<IpAddr> = vec![];
    let mut v6: Vec<IpAddr> = vec![];
    for item in v["Self"]["TailscaleIPs"].as_array().into_iter().flatten() {
        let Ok(ip) = s(item).trim().parse::<IpAddr>() else { continue };
        if !is_tailscale_ip(ip) { continue; }
        match ip {
            IpAddr::V4(a) if !v4.contains(&IpAddr::V4(a)) => v4.push(IpAddr::V4(a)),
            IpAddr::V6(a) if !v6.contains(&IpAddr::V6(a)) => v6.push(IpAddr::V6(a)),
            _ => {}
        }
    }
    let _ = (Ipv4Addr::UNSPECIFIED, Ipv6Addr::UNSPECIFIED);
    v4.extend(v6);
    v4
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

/// Extracts an activation URL from `tailscale serve` output, restricted strictly to Tailscale Serve/HTTPS admin paths.
fn extract_serve_action_url(output: &str) -> Option<String> {
    for raw in output.split_whitespace() {
        let candidate = raw.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '\'' | '"' | ',' | '.' | ';' | ':'));
        if candidate.len() > 512 || !candidate.starts_with("https://login.tailscale.com/") || candidate.chars().any(char::is_control) {
            continue;
        }
        let Ok(url) = reqwest::Url::parse(candidate) else { continue };
        if url.scheme() != "https" || url.host_str() != Some("login.tailscale.com") || !url.username().is_empty() || url.password().is_some() {
            continue;
        }
        if SERVE_ACTION_PREFIXES.iter().any(|p| url.path().starts_with(p)) {
            return Some(url.to_string());
        }
    }
    None
}

/// Classifies `tailscale serve --bg` failure without ever returning raw CLI stdout/stderr.
fn classify_serve_failure(out: &runtime::Output) -> (&'static str, Option<String>) {
    let combined = format!("{}\n{}", out.stdout, out.stderr);
    let lower = combined.to_ascii_lowercase();
    let action_url = extract_serve_action_url(&combined);
    if action_url.is_some()
        || ["serve is not enabled", "https is not enabled", "enable https", "enable serve", "magicdns"]
            .iter()
            .any(|k| lower.contains(k))
    {
        return ("tailscale_serve_disabled", action_url);
    }
    if out.code == 124 {
        return ("tailscale_timeout", None);
    }
    if ["access denied", "permission denied", "--operator", "must be root", "requires root"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return ("tailscale_permission_denied", None);
    }
    ("tailscale_serve_failed", None)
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

/// Internal helper for precheck: local Tailnet IPs + whether Tailscale Serve already targets the configured port.
/// Only returns IPs when `host` matches this computer's own `Self.DNSName`.
pub(super) fn self_network_info(root: &Path, host: &str, port: u16) -> (Vec<IpAddr>, bool) {
    let target = host.trim().to_ascii_lowercase();
    let target = target.strip_suffix(":443").unwrap_or(&target).trim_end_matches('.');
    let clis = find_clis(&runtime::cli_search_paths(root), APP_CLI.map(Path::new));
    for cli in &clis {
        let Some(v) = query(root, cli, &["status", "--json"]) else { continue };
        let (state, dns) = parse_status(&v);
        if state != "running" { continue; }
        let serving = dns.as_deref().is_some_and(|h| query(root, cli, &["serve", "status", "--json"]).is_some_and(|sv| parse_serve(&sv, h, port).0));
        let ips = if dns.as_deref() == Some(target) { parse_self_ips(&v) } else { vec![] };
        return (ips, serving);
    }
    (vec![], false)
}

fn enable_serve_with_clis(root: &Path, clis: &[Cli]) -> Result<Http> {
    let port = config::read_raw(root).unwrap_or_default().port;
    if port < 1024 {
        return Ok(crate::http::error_tr(root, 400, "remote_port_invalid", &[("value", &port.to_string())]));
    }
    let Some((cli, state, _host)) = best(root, clis) else {
        let ts = probe(root, clis);
        return Ok((200, json!({"ok": false, "code": "tailscale_not_installed", "error": i18n::t(root, "err.tailscale_not_installed", &[]), "tailscale": ts})));
    };
    if state != "running" {
        let code = if state == "needs_login" { "tailscale_needs_login" } else { "tailscale_stopped" };
        let ts = probe(root, clis);
        return Ok((200, json!({"ok": false, "code": code, "error": i18n::t(root, &format!("err.{code}"), &[]), "tailscale": ts})));
    }
    let port_arg = port.to_string();
    // Hardcoded private-network `serve --bg <port>` only: never accepts user args and never enables Funnel.
    let out = run_cli(root, cli, &["serve", "--bg", &port_arg], SERVE_TIMEOUT_SECONDS);
    let fresh = probe(root, clis);
    if out.code == 0 && fresh["serving"] == true {
        return Ok((200, json!({"ok": true, "tailscale": fresh})));
    }
    let (code, action_url) = classify_serve_failure(&out);
    let mut body = json!({"ok": false, "code": code, "error": i18n::t(root, &format!("err.{code}"), &[]), "tailscale": fresh});
    if let Some(url) = action_url { body["action_url"] = json!(url); }
    Ok((200, body))
}

/// `GET /api/remote/tailscale`, console port only.
pub fn status_api(root: &Path) -> Result<Http> {
    Ok((200, probe(root, &find_clis(&runtime::cli_search_paths(root), APP_CLI.map(Path::new)))))
}

/// `POST /api/remote/tailscale/serve`, console port only, triggered only by an explicit user click.
pub fn enable_serve_api(root: &Path) -> Result<Http> {
    enable_serve_with_clis(root, &find_clis(&runtime::cli_search_paths(root), APP_CLI.map(Path::new)))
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

    #[test]
    fn action_url_extraction_only_allows_tailscale_serve_and_https_paths() {
        assert_eq!(
            extract_serve_action_url("Serve is not enabled on your tailnet.\nTo enable, visit:\n  https://login.tailscale.com/f/serve?node=n123456.\n"),
            Some("https://login.tailscale.com/f/serve?node=n123456".into()),
        );
        assert_eq!(
            extract_serve_action_url("Enable HTTPS at https://login.tailscale.com/admin/dns)"),
            Some("https://login.tailscale.com/admin/dns".into()),
        );
        for rejected in [
            "AuthURL: https://login.tailscale.com/a/secret-login-token",
            "https://evil.example/f/serve?node=1",
            "http://login.tailscale.com/f/serve?node=1",
            "https://user@login.tailscale.com/f/serve?node=1",
            "https://login.tailscale.com/admin/machines",
        ] {
            assert_eq!(extract_serve_action_url(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn self_ip_filter_only_accepts_tailscale_ranges() {
        let ips = parse_self_ips(&json!({"Self": {"TailscaleIPs": ["127.0.0.1", "8.8.8.8", "100.63.0.1", "100.64.0.1", "100.127.255.254", "100.128.0.1", "fd7a:115c:a1e0::42", "fe80::1"]}}));
        let strs: Vec<String> = ips.into_iter().map(|ip| ip.to_string()).collect();
        assert_eq!(strs, vec!["100.64.0.1", "100.127.255.254", "fd7a:115c:a1e0::42"]);
    }

    #[cfg(unix)]
    #[test]
    fn enable_serve_runs_fixed_bg_command_extracts_auth_url_and_hides_account_data() {
        let root = util::test_root();
        let (r, bin, log, marker) = (root.path(), root.path().join("bin"), root.path().join("serve.log"), root.path().join("served"));
        std::fs::create_dir_all(&bin).unwrap();
        let script = bin.join("tailscale");
        // 1. Not installed.
        let (st, v) = enable_serve_with_clis(r, &[]).unwrap();
        assert_eq!((st, &v["ok"], &v["code"]), (200, &json!(false), &json!("tailscale_not_installed")));
        // 2. Serve disabled in tailnet: extracts whitelisted URL, drops account MARKER.
        std::fs::write(&script, format!(
            "#!/bin/sh\necho \"$TAILSCALE_BE_CLI $*\" >> '{}'\ncase \"$1\" in\n  status) echo '{{\"BackendState\":\"Running\",\"AuthURL\":\"MARKER\",\"Self\":{{\"DNSName\":\"pc.tailnet.ts.net.\"}}}}' ;;\n  serve) if [ \"$2\" = status ]; then [ -f '{}' ] && echo '{{\"Web\":{{\"pc.tailnet.ts.net:443\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"http://127.0.0.1:3723\"}}}}}}}}}}' || echo '{{}}'; else echo 'Serve is not enabled for MARKER. Visit https://login.tailscale.com/f/serve?node=abc123' >&2; exit 1; fi ;;\nesac\n",
            log.display(), marker.display()
        )).unwrap();
        platform::set_executable(&script);
        let clis = find_clis(std::slice::from_ref(&bin), None);
        let (st, v) = enable_serve_with_clis(r, &clis).unwrap();
        assert_eq!((st, &v["ok"], &v["code"], &v["action_url"]), (200, &json!(false), &json!("tailscale_serve_disabled"), &json!("https://login.tailscale.com/f/serve?node=abc123")));
        assert!(!v.to_string().contains("MARKER"));
        assert!(util::read_text(&log).unwrap().contains("1 serve --bg 3723\n"));
        // 3. Succeeds and never passes funnel.
        std::fs::write(&script, format!(
            "#!/bin/sh\necho \"$TAILSCALE_BE_CLI $*\" >> '{}'\ncase \"$1\" in\n  status) echo '{{\"BackendState\":\"Running\",\"Self\":{{\"DNSName\":\"pc.tailnet.ts.net.\"}}}}' ;;\n  serve) if [ \"$2\" = status ]; then [ -f '{}' ] && echo '{{\"Web\":{{\"pc.tailnet.ts.net:443\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"http://127.0.0.1:3723\"}}}}}}}}}}' || echo '{{}}'; else touch '{}'; exit 0; fi ;;\nesac\n",
            log.display(), marker.display(), marker.display()
        )).unwrap();
        platform::set_executable(&script);
        let _ = std::fs::remove_file(&log);
        let (st, v) = enable_serve_with_clis(r, &clis).unwrap();
        assert_eq!((st, &v["ok"], &v["tailscale"]["serving"], &v["tailscale"]["funnel"]), (200, &json!(true), &json!(true), &json!(false)));
        let calls = util::read_text(&log).unwrap();
        assert!(calls.contains("1 serve --bg 3723\n") && !calls.contains("funnel"));
    }
}
