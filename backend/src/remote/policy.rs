//! What a paired device may call: default deny, exact match on method and raw path. A new endpoint stays
//! unreachable from the remote listener until it is listed here (and in the expected table of the test below).
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope { Read, Operate, Approve }
impl Scope {
    pub const ALL: [Self; 3] = [Self::Read, Self::Operate, Self::Approve];
    pub fn parse(raw: &str) -> Option<Self> { match raw { "read" => Some(Self::Read), "operate" => Some(Self::Operate), "approve" => Some(Self::Approve), _ => None } }
}

const GET_READ: &[&str] = &[
    "/api/overview", "/api/domains", "/api/settings/locale", "/api/settings/appearance", "/api/proposals", "/api/proposals/session/events",
    "/api/proposals/session/stream", "/api/todos/artifacts", "/api/todos/attachments", "/api/todos/card", "/api/message/context", "/api/outbox", "/api/html_view",
    "/api/chat/sessions", "/api/chat/session", "/api/chat/main", "/api/chat/main/history", "/api/chat/active", "/api/chat/engines", "/api/chat/queue", "/api/chat/spawns", "/api/chat/child",
    "/api/chat/permission/pending", "/api/sessions/queue", "/api/remote/events", "/api/remote/me",
    "/api/voice/status",
];
/// Not a low-risk scope: a chat message can start a task (design remote-access.md §5).
const POST_OPERATE: &[&str] = &[
    "/api/todos/add", "/api/todos/update", "/api/todos/toggle", "/api/todos/card/feedback", "/api/outbox/update", "/api/chat/ask", "/api/chat/steer", "/api/chat/cancel",
    "/api/chat/queue", "/api/chat/queue/remove", "/api/chat/queue/resume", "/api/proposals/session/stop",
    "/api/sessions/send", "/api/sessions/queue/remove", "/api/sessions/queue/resume",
    "/api/chat/dispatch/stop", "/api/chat/dispatch/retry", "/api/chat/children/seen", "/api/chat/children/hide", "/api/chat/children/rename",
    "/api/voice/transcribe",
];
const POST_APPROVE: &[&str] = &[
    "/api/chat/permission/decide",
];

/// `/api/deliverables/<domain>/<proposal>/<index>` without dot segments or encoded separators.
fn is_deliverable(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/deliverables/") else { return false };
    let lower = rest.to_ascii_lowercase();
    let segs: Vec<&str> = rest.split('/').collect();
    segs.len() == 3 && segs.iter().all(|s| !matches!(*s, "" | "." | "..")) && !["%2f", "%5c", "%2e", "\\"].iter().any(|bad| lower.contains(bad))
}

/// `/api/chat/attachments/<session>` (upload, `file` = false) or `/api/chat/attachments/<session>/<id>` (download): ids
/// exactly as the store writes them, so nothing percent-encoded gets through.
fn is_attachment(path: &str, file: bool) -> bool {
    let Some(rest) = path.strip_prefix("/api/chat/attachments/") else { return false };
    let (session, id) = rest.split_once('/').map_or((rest, None), |(s, id)| (s, Some(id)));
    session.trim() == session && crate::chat::valid_session_id(session) && id.is_some() == file && id.is_none_or(crate::chat_attachments::valid_id)
}

/// `/api/proposals/<domain>/<id>/design` (the plan, `action` = `None`) or `…/design/<action>`: ids of plain store characters.
fn is_design(path: &str, action: Option<&str>) -> bool {
    let Some(rest) = path.strip_prefix("/api/proposals/") else { return false };
    let (domain, id, given) = match rest.split('/').collect::<Vec<_>>()[..] {
        [d, i, "design"] => (d, i, None),
        [d, i, "design", a] => (d, i, Some(a)),
        _ => return false,
    };
    given == action && [domain, id].into_iter().all(crate::util::valid_store_id) && crate::proposals::valid_proposal_id(id)
}

/// `…/design/approve`: like a card, only the version on the phone's screen may be approved.
pub fn is_plan_approval(path: &str) -> bool { is_design(path, Some("approve")) }

/// The scope a device needs for this request; `None` = not available remotely.
pub fn required_scope(method: &str, path: &str) -> Option<Scope> {
    match method {
        "GET" if GET_READ.contains(&path) || is_deliverable(path) || is_attachment(path, true) || is_design(path, None) => Some(Scope::Read),
        "POST" if path == "/api/chat/attach" => Some(Scope::Read),
        "POST" if POST_OPERATE.contains(&path) || is_attachment(path, false) => Some(Scope::Operate),
        "POST" if POST_APPROVE.contains(&path) || is_plan_approval(path) || is_design(path, Some("revise")) => Some(Scope::Approve),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every route literal of the non-test part of a source file.
    fn literals(src: &str) -> BTreeSet<String> {
        let src = src.replace("\r\n", "\n");
        let code = src.split("#[cfg(test)]\nmod ").next().unwrap();
        crate::util::matches(r#""(/api/[^"?]*|/mcp)[?"]"#, code).into_iter().map(|h| h.groups[1].clone()).collect()
    }

    #[test]
    fn only_the_listed_routes_are_reachable_remotely() {
        use Scope::*;
        let server = [include_str!("../bin/zeno-server.rs"), include_str!("../bin/zeno-server/remote.rs")];
        let known: BTreeSet<String> = server.into_iter().chain([include_str!("../api.rs"), include_str!("../verify/mod.rs")]).flat_map(literals).collect();
        assert!(known.len() > 100 && known.contains("/mcp") && known.contains("/api/config") && known.contains("/api/chat/dispatch"), "{}", known.len());
        // Spelled out here on purpose: widening remote access must show up as a change of this table.
        let expected: BTreeSet<(&str, &str, Scope)> = [
            ("GET", "/api/overview", Read), ("GET", "/api/domains", Read), ("GET", "/api/settings/locale", Read), ("GET", "/api/settings/appearance", Read), ("GET", "/api/proposals", Read),
            ("GET", "/api/proposals/session/events", Read), ("GET", "/api/proposals/session/stream", Read),
            ("GET", "/api/todos/artifacts", Read), ("GET", "/api/todos/attachments", Read), ("GET", "/api/todos/card", Read), ("GET", "/api/message/context", Read), ("GET", "/api/outbox", Read), ("GET", "/api/html_view", Read),
            ("GET", "/api/chat/sessions", Read), ("GET", "/api/chat/session", Read), ("GET", "/api/chat/main", Read), ("GET", "/api/chat/main/history", Read), ("GET", "/api/chat/active", Read), ("GET", "/api/chat/permission/pending", Read),
            ("GET", "/api/chat/engines", Read), ("GET", "/api/chat/queue", Read), ("GET", "/api/chat/spawns", Read), ("GET", "/api/chat/child", Read), ("GET", "/api/sessions/queue", Read), ("GET", "/api/remote/events", Read), ("GET", "/api/remote/me", Read),
            ("POST", "/api/chat/attach", Read),
            ("POST", "/api/todos/add", Operate), ("POST", "/api/todos/update", Operate), ("POST", "/api/todos/toggle", Operate), ("POST", "/api/todos/card/feedback", Operate), ("POST", "/api/outbox/update", Operate),
            ("POST", "/api/chat/ask", Operate), ("POST", "/api/chat/steer", Operate), ("POST", "/api/chat/cancel", Operate), ("POST", "/api/chat/queue", Operate),
            ("POST", "/api/chat/queue/remove", Operate), ("POST", "/api/chat/queue/resume", Operate),
            ("POST", "/api/proposals/session/stop", Operate), ("POST", "/api/sessions/send", Operate),
            ("POST", "/api/sessions/queue/remove", Operate), ("POST", "/api/sessions/queue/resume", Operate),
            ("POST", "/api/chat/dispatch/stop", Operate), ("POST", "/api/chat/dispatch/retry", Operate), ("POST", "/api/chat/children/seen", Operate), ("POST", "/api/chat/children/hide", Operate), ("POST", "/api/chat/children/rename", Operate),
            ("POST", "/api/chat/permission/decide", Approve),
            ("GET", "/api/voice/status", Read), ("POST", "/api/voice/transcribe", Operate),
        ].into();
        for (_, path, _) in &expected { assert!(known.contains(*path), "{path} is not a route"); }
        let mut open = BTreeSet::new();
        for m in ["GET", "POST", "PUT", "DELETE", "HEAD", "OPTIONS"] {
            for p in &known { if let Some(scope) = required_scope(m, p) { open.insert((m, p.as_str(), scope)); } }
        }
        assert_eq!(open, expected);
    }

    #[test]
    fn paths_are_matched_raw_and_deliverables_need_three_plain_segments() {
        for p in ["//api/overview", "/api/overview/", "/api/%6fverview", "/API/overview", "/api/overview;x", "/api/./overview", "", "/"] { assert_eq!(required_scope("GET", p), None, "{p}"); }
        assert_eq!(required_scope("get", "/api/overview"), None);
        assert_eq!(required_scope("GET", "/api/deliverables/work/p_1/1"), Some(Scope::Read));
        for p in ["work/p_1", "work/p_1/1/2", "work//1", "../p_1/1", "work/./1", "work/p_1/..", "work/p_1/..%2F1", "work/p%5c1/1", "work/%2E%2e/1", "work/p_1/", ""] {
            assert_eq!(required_scope("GET", &format!("/api/deliverables/{p}")), None, "{p}");
        }
        assert_eq!(required_scope("POST", "/api/deliverables/work/p_1/1"), None);
    }

    #[test]
    fn a_plan_is_read_and_answered_by_plain_ids_only() {
        let at = |m: &str, rest: &str| required_scope(m, &format!("/api/proposals/{rest}"));
        assert_eq!((at("GET", "work/p_1a2b/design"), at("POST", "work/p_1a2b/design/approve"), at("POST", "side-project/p_1a2b/design/revise")), (Some(Scope::Read), Some(Scope::Approve), Some(Scope::Approve)));
        assert_eq!((at("POST", "work/p_1a2b/design"), at("GET", "work/p_1a2b/design/approve"), at("PUT", "work/p_1a2b/design"), at("DELETE", "work/p_1a2b/design")), (None, None, None, None));
        for ids in ["", "work", "p_1a2b", "work/", "/p_1a2b", "work//p_1a2b", "work/p_1a2b/x", "work/p_1", "../p_1a2b", "work/..", "work/....", "./p_1a2b", "work/p_1a2b%2f", "work/%2e%2e", "work%2Fp_1a2b", "work/p_1a2b%5c", "work/p_1a2b\\x",
            "work/p_1a2b.json", "wo.rk/p_1a2b", "work/p_1a2b;x", "work/ p_1a2b", "work /p_1a2b", "work/%70_1a2b", &format!("work/{}", "p".repeat(65))] {
            assert_eq!((at("GET", &format!("{ids}/design")), at("POST", &format!("{ids}/design/approve")), at("POST", &format!("{ids}/design/revise"))), (None, None, None), "{ids}");
        }
        for tail in ["design/", "Design", "design/approve/", "design/approve/x", "design/reject", "design/", "design//approve", "design%2fapprove", "", "verify"] { for m in ["GET", "POST"] { assert_eq!(at(m, &format!("work/p_1a2b/{tail}")), None, "{m} {tail}"); } }
    }

    #[test]
    fn attachments_need_a_plain_session_and_a_stored_id() {
        let at = |m: &str, rest: &str| required_scope(m, &format!("/api/chat/attachments/{rest}"));
        for s in ["s_abc123", "main"] {
            let file = format!("{s}/0123456789abcdef.png");
            assert_eq!((at("POST", s), at("GET", &file)), (Some(Scope::Operate), Some(Scope::Read)), "{s}");
            assert_eq!((at("GET", s), at("POST", &file), at("DELETE", &file), at("PUT", s)), (None, None, None, None), "{s}");
        }
        for s in ["", "/", "abc", ".", "..", "....", "s_abc123/", "/s_abc123", "s_abc.123", "s_abc%2f123", "s%5Fabc123", "s_abc123%20", " s_abc123", "s_abc\\123", "s_abc123;x", &"x".repeat(65)] { assert_eq!(at("POST", s), None, "{s}"); }
        for f in ["s_abc123/", "s_abc123//0123456789abcdef.png", "s_abc123/0123456789abcdef.png/", "s_abc123/0123456789abcdef.png/x", "s_abc123/0123456789ABCDEF.png", "s_abc123/0123456789abcdef", "s_abc123/0123456789abcdef.exe",
            "s_abc123/0123456789abcdef.pdf.meta.json", "s_abc123/0123456789abcdef.pdf.extracted.txt", "s_abc123/../secret.png", "s_abc123/%2e%2e%2fsecret.png", "s_abc123/0123456789abcdef%2epng", "../s_abc123/0123456789abcdef.png", "..%2fx/0123456789abcdef.png"] { assert_eq!(at("GET", f), None, "{f}"); }
    }
}
