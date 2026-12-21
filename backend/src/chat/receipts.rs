//! Card / session receipts shared by every chat engine: card-claim detection in assistant text and the
//! `list_session_proposals` chat tool.
use super::*;

pub(super) fn claims_approval(text: &str) -> bool {
    ["批准", "审批", "approve", "approval"]
        .iter()
        .any(|w| text.to_lowercase().contains(w))
}
pub(super) fn claims_card(text: &str) -> bool {
    static CLAIM: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy_regex::Regex::new(r"(?i)(卡片?|任务会话).{0,10}(已|成功|刚刚|已经)(经|为你|重新|再次|成功|被|新)*(生成|创建|建好|起草|发出|提交|准备好)|已(经|为你|重新|再次|成功)*(生成|创建|建好|起草|发出|提交).{0,22}卡|点(击|一下|按)?.{0,18}(卡片?.{0,12}(批准|审批)|批准并创建会话)|卡片?.{0,10}(待|等待).{0,5}(批准|审批)|\b(card|proposal)\b.{0,30}\b(created|generated|ready|drafted|pending approval)\b|\b((re)?created|(re)?generated|drafted)\b.{0,35}\b(card|proposal)\b|\b(click|press|tap)\b.{0,30}\bapprove\b").unwrap()
    });
    text.replace(['*', '`'], "")
        .split(['。', '！', '？', '\n', ';', '；'])
        .any(|part| {
            let lower = part.to_lowercase();
            ![
                "没有",
                "未能",
                "尚未",
                "未生成",
                "无法",
                "没能",
                "并未",
                "不能",
                "不要",
                "之前",
                "上次",
                "上一轮",
                "已有",
                "原卡",
                "not ",
                "n't ",
                "previous",
                "existing",
                "earlier",
            ]
            .iter()
            .any(|x| lower.contains(x))
                && CLAIM.is_match(part).unwrap_or(false)
        })
}

pub(super) fn status(root: &Path, focus: &str, session: &str) -> Value {
    if session.is_empty() {
        return json!({"ok":false,"error":"missing chat session"});
    }
    let Ok(reg) = Todos::new(root).registry() else {
        return json!({"ok":false,"error":"domain configuration unavailable"});
    };
    let mut cards: Vec<_> = reg
        .domains
        .iter()
        .filter(|d| focus == "all" || focus == d.id)
        .flat_map(|d| proposals::read_domain_proposals(root, &d.id))
        .filter(|p| p.session_id.as_deref() == Some(session))
        .collect();
    cards.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let items:Vec<_>=cards.into_iter().take(10).map(|p|{
        let receipt=p.receipt.as_ref();
        let mut state=receipt.and_then(|r|r.session_status.clone());
        if p.status=="executed" && receipt.is_some_and(|r|r.harvested_at.is_none()) {
            if let Some(snap)=proposals::probe_session(root,&p){state=Some(snap.state.as_str().to_owned())}
        }
        let failed=p.status=="failed"||matches!(state.as_deref(),Some("failed"|"cancelled"));
        let mut reason=p.last_error.clone().or_else(||receipt.and_then(|r|r.result_summary.clone()));
        if failed && let Some(r)=receipt && crate::runners::is_managed_cli_runner(&r.runner_id){
            if let Some(error)=crate::runners::events::read_events(root,&r.session_id,0,25).into_iter().rev().find(|e|e.kind=="error").and_then(|e|e.text.or(e.summary)){reason=Some(error);}
        }
        let clean=|raw:&str,n|crate::untrusted::text(&clip(&providers::redact_secrets(raw),n,"…"));
        json!({"id":p.id,"domain":p.domain,"title":clean(&p.payload.title,120),"status":p.status,"session_status":state,"error":reason.filter(|_|failed).map(|e|clean(&e,500))})
    }).collect();
    json!({"ok":true,"items":items})
}
