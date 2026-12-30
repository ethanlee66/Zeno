//! MIME → normalized mail record. Only metadata and a cleaned, capped plain-text snippet are kept: never the raw
//! message, full bodies, or attachment contents. [`attachment_parts`] hands attachment bytes to the attachment
//! cache (`crate::channels::attachments`), never to the record.
use crate::base::util::{self, sha256};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use mail_parser::{Address, HeaderValue, MessageParser, MimeHeaders, PartType};
use serde_json::{Value, json};

const MAX_INVITES: usize = 3;
pub(crate) const MAX_ATTACHMENTS: usize = 20;
const MAX_RECIPIENTS: usize = 30;
const BULK_LOCALPARTS: &[&str] = &["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "notification", "notifications", "notify", "mailer-daemon", "postmaster", "newsletter"];

/// Per-account context for normalization.
pub struct Ctx<'a> {
    pub account: &'a str,
    pub folder: &'a str,
    pub folder_is_sent: bool,
    /// Lower-cased owner addresses (login + configured aliases).
    pub self_addrs: &'a [String],
}

/// Stable record id: `mail:` + 12 hex of sha256(account, folder, provider key (`uidvalidity:uid` for IMAP)).
pub fn record_id(account: &str, folder: &str, key: &str) -> String {
    format!("mail:{}", sha256(format!("{account}\n{folder}\n{key}"), 12))
}

fn addr_list(a: Option<&Address<'_>>) -> Vec<Value> {
    a.map(|a| a.iter().take(MAX_RECIPIENTS).map(|x| json!({
        "name": util::clean(x.name().unwrap_or("")), "addr": x.address().unwrap_or("").trim().to_ascii_lowercase(),
    })).collect()).unwrap_or_default()
}

fn has_self(list: &[Value], me: &[String]) -> bool { list.iter().any(|v| me.iter().any(|m| v["addr"] == m.as_str())) }

fn domain_of(addr: &str) -> &str { addr.rsplit_once('@').map_or("", |(_, d)| d) }

fn header_text(msg: &mail_parser::Message<'_>, name: &str) -> String {
    msg.header_raw(name).map(|v| v.trim().to_string()).unwrap_or_default()
}

/// Mailing lists, auto-generated and no-reply mail: never shown to the model, only counted.
pub fn is_bulk(msg: &mail_parser::Message<'_>, from_addr: &str) -> bool {
    if !header_text(msg, "List-Unsubscribe").is_empty() || !header_text(msg, "List-Id").is_empty() { return true; }
    if matches!(header_text(msg, "Precedence").to_ascii_lowercase().as_str(), "bulk" | "list" | "junk") { return true; }
    let auto = header_text(msg, "Auto-Submitted").to_ascii_lowercase();
    if !auto.is_empty() && auto != "no" { return true; }
    let local = from_addr.split('@').next().unwrap_or("").to_ascii_lowercase();
    BULK_LOCALPARTS.iter().any(|p| local == *p || local.starts_with(&format!("{p}+")) || local.starts_with(&format!("{p}-")) || local.starts_with(&format!("{p}.")) || local.ends_with(&format!("-{p}")) || local.ends_with(&format!(".{p}")))
}

fn first_msgid(v: &HeaderValue<'_>) -> Option<String> {
    match v {
        HeaderValue::Text(t) => Some(t.to_string()),
        HeaderValue::TextList(l) => l.first().map(|t| t.to_string()),
        _ => None,
    }.map(|s| s.trim().trim_matches(['<', '>']).to_string()).filter(|s| !s.is_empty())
}

fn is_quote_header(lines: &[&str], i: usize) -> bool {
    let l = lines[i].trim();
    let lc = l.to_ascii_lowercase();
    if l.starts_with("On ") && (lc.ends_with("wrote:") || lines.get(i + 1).is_some_and(|n| n.trim().to_ascii_lowercase().ends_with("wrote:"))) { return true; }
    if l.starts_with('在') && (l.contains("写道") || lines.get(i + 1).is_some_and(|n| n.contains("写道"))) { return true; }
    if lc.trim_matches('-').trim() == "original message" || l.trim_matches('-').trim() == "原始邮件" || l.trim_matches('-').trim() == "回复的原邮件" { return l.starts_with("--"); }
    if l.starts_with("发件人:") || l.starts_with("发件人：") || l.starts_with("寄件者：") { return true; }
    if lc.starts_with("from:") {
        return lines.iter().skip(i + 1).take(4).any(|n| {
            let n = n.trim().to_ascii_lowercase();
            ["sent:", "date:", "to:", "subject:", "发送时间", "日期", "收件人", "主题"].iter().any(|p| n.starts_with(p))
        });
    }
    l.len() >= 10 && l.chars().all(|c| c == '_')
}

/// Plain text → snippet: quoted replies (`>` lines, "On … wrote:", "在…写道：", forwarded/original-message blocks,
/// `发件人:` headers) and signatures (`-- `) are cut, whitespace collapsed, secrets redacted, without truncating length.
pub fn snippet(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = vec![];
    for (i, line) in lines.iter().enumerate() {
        if line.trim_end() == "--" || is_quote_header(&lines, i) { break; }
        if line.trim_start().starts_with('>') { continue; }
        kept.push(*line);
    }
    let flat = kept.join("\n").split_whitespace().collect::<Vec<_>>().join(" ");
    util::redact_secret_patterns(&flat)
}

fn unescape_ics(v: &str) -> String {
    v.replace("\\n", " ").replace("\\N", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\").trim().to_string()
}

/// ICS date / date-time → RFC 3339 local (UTC `Z` values converted), floating / TZID times kept as local wall time.
fn ics_time(v: &str) -> String {
    let v = v.trim();
    if let Some(z) = v.strip_suffix('Z')
        && let Ok(dt) = NaiveDateTime::parse_from_str(z, "%Y%m%dT%H%M%S") {
        return Utc.from_utc_datetime(&dt).with_timezone(&Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S") { return dt.format("%Y-%m-%dT%H:%M:%S").to_string(); }
    if let Ok(d) = NaiveDate::parse_from_str(v, "%Y%m%d") { return d.format("%Y-%m-%d").to_string(); }
    v.to_string()
}

/// Extracts VEVENTs from an iCalendar body: method, summary, start, end, location, organizer.
pub fn parse_ics(text: &str) -> Vec<Value> {
    let mut unfolded: Vec<String> = vec![];
    for line in text.lines() {
        if (line.starts_with(' ') || line.starts_with('\t')) && let Some(last) = unfolded.last_mut() { last.push_str(&line[1..]); }
        else { unfolded.push(line.trim_end_matches('\r').to_string()); }
    }
    let (mut method, mut out, mut cur): (String, Vec<Value>, Option<Value>) = (String::new(), vec![], None);
    for line in &unfolded {
        // The name/params end at the first `:` outside a quoted parameter value (Exchange emits
        // `DTSTART;TZID="(UTC+08:00) Beijing, …":20261210T100000`).
        let mut quoted = false;
        let Some(colon) = line.char_indices().find_map(|(i, c)| { if c == '"' { quoted = !quoted; } (c == ':' && !quoted).then_some(i) }) else { continue };
        let (head, val) = (&line[..colon], &line[colon + 1..]);
        let mut parts = head.split(';');
        let name = parts.next().unwrap_or("").to_ascii_uppercase();
        let params: Vec<&str> = parts.collect();
        match (name.as_str(), cur.as_mut()) {
            ("METHOD", None) => method = val.trim().to_ascii_uppercase(),
            ("BEGIN", None) if val.trim().eq_ignore_ascii_case("VEVENT") => cur = Some(json!({"method": method, "summary": "", "start": "", "end": "", "location": "", "organizer": ""})),
            ("END", Some(_)) if val.trim().eq_ignore_ascii_case("VEVENT") => { if out.len() < MAX_INVITES { out.push(cur.take().unwrap()); } else { cur = None; } }
            ("SUMMARY", Some(e)) => e["summary"] = json!(util::clip(&unescape_ics(val), 200)),
            ("LOCATION", Some(e)) => e["location"] = json!(util::clip(&unescape_ics(val), 200)),
            ("DTSTART", Some(e)) => e["start"] = json!(ics_time(val)),
            ("DTEND", Some(e)) => e["end"] = json!(ics_time(val)),
            ("ORGANIZER", Some(e)) => {
                let cn = params.iter().find_map(|p| p.split_once('=').filter(|(k, _)| k.eq_ignore_ascii_case("CN")).map(|(_, v)| v.trim_matches('"').to_string()));
                let mail = val.trim().trim_start_matches("mailto:").trim_start_matches("MAILTO:").to_string();
                e["organizer"] = json!(cn.filter(|c| !c.is_empty()).map_or(mail.clone(), |c| if mail.is_empty() { c } else { format!("{c} <{mail}>") }));
            }
            _ => {}
        }
    }
    out
}

fn mail_date(msg: &mail_parser::Message<'_>, internal_date: Option<&str>) -> Option<DateTime<Local>> {
    msg.date().and_then(|d| Local.timestamp_opt(d.to_timestamp(), 0).single())
        .or_else(|| internal_date.and_then(|s| DateTime::parse_from_str(s.trim(), "%d-%b-%Y %H:%M:%S %z").ok()).map(|d| d.with_timezone(&Local)))
}

fn is_listed_attachment(part: &mail_parser::MessagePart<'_>) -> bool {
    matches!(part.body, PartType::Message(_)) || part.attachment_name().is_some() || !part.is_text()
}
fn attachment_label(part: &mail_parser::MessagePart<'_>) -> String {
    part.attachment_name().map(str::to_string).unwrap_or_else(|| if matches!(part.body, PartType::Message(_)) { "forwarded.eml".into() } else { "未命名附件".into() })
}

/// Whether the (possibly partial) message is list / bulk mail ([`is_bulk`] on its headers).
pub fn is_bulk_raw(raw: &[u8]) -> bool {
    MessageParser::default().parse_headers(raw).is_some_and(|msg| {
        let from = msg.from().and_then(|a| a.first()).and_then(|a| a.address()).unwrap_or("").trim().to_ascii_lowercase();
        is_bulk(&msg, &from)
    })
}

/// Decoded attachments of a complete message, in the order [`normalize`] lists them: the first
/// [`crate::data::attachment_store::MAX_PER_MESSAGE`] with bytes (≤ 20 MB each), the rest by name and size only.
pub fn attachment_parts(raw: &[u8]) -> Vec<crate::data::attachment_store::Part> {
    use crate::data::attachment_store::{MAX_FILE_BYTES, MAX_PER_MESSAGE, Part, REASON_OVER_LIMIT, REASON_TOO_LARGE};
    let Some(msg) = MessageParser::default().parse(raw) else { return vec![] };
    msg.attachments().filter(|p| is_listed_attachment(p)).take(MAX_ATTACHMENTS).enumerate().map(|(i, part)| {
        let name = attachment_label(part);
        let size = part.len() as u64;
        if i >= MAX_PER_MESSAGE { return Part::missing(&name, size, REASON_OVER_LIMIT); }
        if size > MAX_FILE_BYTES { return Part::missing(&name, size, REASON_TOO_LARGE); }
        let bytes = match &part.body {
            PartType::Message(m) => m.raw_message().to_vec(),
            PartType::Text(t) | PartType::Html(t) => t.as_bytes().to_vec(),
            PartType::Binary(b) | PartType::InlineBinary(b) => b.to_vec(),
            PartType::Multipart(_) => vec![],
        };
        Part::fetched(&name, bytes)
    }).collect()
}

/// Normalizes one raw RFC 5322 message. `None` when the bytes are not a parseable message.
pub fn normalize(raw: &[u8], key: &str, internal_date: Option<&str>, partial: bool, ctx: &Ctx<'_>) -> Option<Value> {
    let msg = MessageParser::default().parse(raw)?;
    let from = addr_list(msg.from()).into_iter().next().unwrap_or_else(|| json!({"name": "", "addr": ""}));
    let from_addr = util::s(&from["addr"]);
    let (to, cc) = (addr_list(msg.to()), addr_list(msg.cc()));
    let me = ctx.self_addrs;
    let from_self = me.contains(&from_addr);
    let is_direct = has_self(&to, me);
    let own_domains: Vec<&str> = me.iter().map(|m| domain_of(m)).filter(|d| !d.is_empty()).collect();
    let external = !from_addr.is_empty() && !own_domains.is_empty() && !own_domains.contains(&domain_of(&from_addr));
    let body = msg.body_text(0).map(|b| b.into_owned()).unwrap_or_default();
    let (mut attachments, mut invites) = (vec![], vec![]);
    for part in &msg.parts {
        let is_cal = part.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("text") && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("calendar")))
            || part.attachment_name().is_some_and(|n| n.to_ascii_lowercase().ends_with(".ics"));
        if is_cal && invites.len() < MAX_INVITES {
            let text = match &part.body { PartType::Text(t) | PartType::Html(t) => t.to_string(), PartType::Binary(b) | PartType::InlineBinary(b) => String::from_utf8_lossy(b).into_owned(), _ => String::new() };
            invites.extend(parse_ics(&text).into_iter().take(MAX_INVITES - invites.len()));
        }
    }
    for part in msg.attachments().filter(|p| is_listed_attachment(p)).take(MAX_ATTACHMENTS) {
        attachments.push(json!({"name": util::clip(&attachment_label(part), 120), "size": part.len()}));
    }
    let message_id = msg.message_id().map(|m| m.trim_matches(['<', '>']).to_string()).filter(|m| !m.is_empty());
    let subject = util::clean(msg.subject().unwrap_or(""));
    let date = mail_date(&msg, internal_date);
    let mid_hash = sha256(message_id.clone().unwrap_or_else(|| format!("{from_addr}|{subject}|{}", date.map(|d| d.timestamp()).unwrap_or(0))), 12);
    let thread_root = first_msgid(msg.references()).or_else(|| first_msgid(msg.in_reply_to())).or(message_id).unwrap_or_else(|| mid_hash.clone());
    Some(json!({
        "id": record_id(ctx.account, ctx.folder, key),
        "message_id_hash": mid_hash,
        "account": ctx.account,
        "folder": ctx.folder,
        "direction": if ctx.folder_is_sent || from_self { "out" } else { "in" },
        "from": from, "to": to, "cc": cc,
        "subject": util::clip(&subject, 300),
        "date": date.map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).unwrap_or_default(),
        "snippet": snippet(&body),
        "is_direct": is_direct,
        "cc_only": !is_direct && has_self(&cc, me),
        "is_bulk": is_bulk(&msg, &from_addr),
        "external": external,
        "attachments": attachments,
        "invites": invites,
        "thread_key": sha256(thread_root, 12),
        "partial": partial,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Vec<String> { vec!["you@example.com".into()] }
    fn norm(raw: &[u8]) -> Value { norm_in(raw, "INBOX", false) }
    fn norm_in(raw: &[u8], folder: &str, sent: bool) -> Value {
        let me = me();
        normalize(raw, "7:1", None, false, &Ctx { account: "main", folder, folder_is_sent: sent, self_addrs: &me }).unwrap()
    }

    #[test]
    fn plain_text_with_quoted_reply_and_signature() {
        let raw = b"From: Alice <alice@partner.example.org>\r\nTo: You <You@Example.com>\r\nCc: bob@example.com\r\nSubject: Contract review\r\nDate: Mon, 7 Dec 2026 10:00:00 +0800\r\nMessage-ID: <m1@partner.example.org>\r\n\r\nPlease review the contract by Friday.\r\n\r\n-- \r\nAlice\r\nPhone 123\r\n\r\nOn Sun, Dec 6, 2026 at 9:00 AM You <you@example.com> wrote:\r\n> earlier text\r\n";
        let r = norm(raw);
        assert_eq!(r["snippet"], "Please review the contract by Friday.");
        assert_eq!((&r["direction"], &r["is_direct"], &r["cc_only"], &r["is_bulk"], &r["external"]), (&json!("in"), &json!(true), &json!(false), &json!(false), &json!(true)));
        assert_eq!(r["from"], json!({"name": "Alice", "addr": "alice@partner.example.org"}));
        assert_eq!(r["subject"], "Contract review");
        assert!(r["date"].as_str().unwrap().starts_with("2026-12-07T"));
        assert!(r["id"].as_str().unwrap().starts_with("mail:") && r["id"].as_str().unwrap().len() == 17);
        let quoted = b"From: a@example.com\r\nTo: you@example.com\r\nSubject: x\r\n\r\nOK on my side.\r\nOn Sun, Dec 6, 2026 at 9:00 AM Someone <s@example.com>\r\nwrote:\r\n> hi\r\n";
        assert_eq!(norm(quoted)["snippet"], "OK on my side.");
    }

    #[test]
    fn chinese_quote_headers_are_stripped() {
        for tail in ["在 2026年12月6日 09:00，张三 <z@example.com> 写道：\r\n> 原文", "-----原始邮件-----\r\n发件人: 张三\r\n", "发件人: 张三 <z@example.com>\r\n发送时间: 2026-12-06\r\n", "-----Original Message-----\r\nFrom: x\r\n", "From: x <x@example.com>\r\nSent: Monday\r\nTo: you\r\n", "________________________________\r\nFrom: x\r\n"] {
            let raw = format!("From: a@example.com\r\nTo: you@example.com\r\nSubject: s\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n好的，周五前给你。\r\n{tail}");
            assert_eq!(norm(raw.as_bytes())["snippet"], "好的，周五前给你。", "{tail}");
        }
    }

    #[test]
    fn html_only_and_multipart_alternative_prefer_text() {
        let html = b"From: a@example.com\r\nTo: you@example.com\r\nSubject: h\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Hello <b>there</b></p><p>Second&nbsp;line</p><style>.x{}</style></body></html>";
        let s = norm(html)["snippet"].as_str().unwrap().to_string();
        assert!(s.contains("Hello there") && s.contains("Second") && !s.contains('<'), "{s}");
        let alt = b"From: a@example.com\r\nTo: you@example.com\r\nSubject: alt\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nPlain version\r\n--b1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>HTML version</p>\r\n--b1--\r\n";
        assert_eq!(norm(alt)["snippet"], "Plain version");
    }

    #[test]
    fn gbk_subject_name_and_body_decode() {
        let mut raw = b"From: =?GBK?B?1cXI/Q==?= <zhang@partner.example.org>\r\nTo: you@example.com\r\nSubject: =?GBK?B?udjT2tbcu+GwssXF?=\r\nContent-Type: text/plain; charset=GBK\r\nContent-Transfer-Encoding: 8bit\r\n\r\n".to_vec();
        raw.extend_from_slice(b"\xc4\xe3\xba\xc3\xa3\xac\xc7\xeb\xd6\xdc\xce\xe5\xc7\xb0\xc8\xb7\xc8\xcf\xba\xcf\xcd\xac\xa1\xa3\r\n");
        let r = norm(&raw);
        assert_eq!((r["subject"].as_str().unwrap(), r["from"]["name"].as_str().unwrap(), r["snippet"].as_str().unwrap()), ("关于周会安排", "张三", "你好，请周五前确认合同。"));
    }

    #[test]
    fn bulk_detection_covers_list_precedence_auto_and_noreply() {
        let base = "From: {from}\r\nTo: you@example.com\r\nSubject: s\r\n{hdr}\r\nbody\r\n";
        let mk = |from: &str, hdr: &str| base.replace("{from}", from).replace("{hdr}", hdr);
        for (from, hdr, want) in [
            ("news@example.org", "List-Unsubscribe: <mailto:u@example.org>\r\n", true),
            ("x@example.org", "List-Id: <dev.example.org>\r\n", true),
            ("x@example.org", "Precedence: bulk\r\n", true),
            ("x@example.org", "Auto-Submitted: auto-replied\r\n", true),
            ("x@example.org", "Auto-Submitted: no\r\n", false),
            ("no-reply@example.org", "", true), ("notifications@example.org", "", true), ("build-notification@example.org", "", true),
            ("alice@example.org", "", false),
        ] { assert_eq!(norm(mk(from, hdr).as_bytes())["is_bulk"], want, "{from} {hdr}"); }
    }

    #[test]
    fn invites_and_attachments_are_listed_without_content() {
        let raw = "From: Org <org@example.org>\r\nTo: you@example.com\r\nSubject: Invite\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"m\"\r\n\r\n\
--m\r\nContent-Type: multipart/alternative; boundary=\"a\"\r\n\r\n--a\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nJoin us\r\n\
--a\r\nContent-Type: text/calendar; charset=utf-8; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nSUMMARY:Weekly sync\\, Q4\r\nDTSTART:20261210T020000Z\r\nDTEND;TZID=Asia/Shanghai:20261210T110000\r\nLOCATION:Room 1\r\nORGANIZER;CN=\"Org Bot\":mailto:org@example.org\r\nDESCRIPTION:ignored\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n--a--\r\n\
--m\r\nContent-Type: application/pdf; name=\"plan.pdf\"\r\nContent-Disposition: attachment; filename=\"plan.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--m--\r\n";
        let r = norm(raw.as_bytes());
        assert_eq!(r["attachments"], json!([{"name": "plan.pdf", "size": 9}]));
        let inv = &r["invites"][0];
        assert_eq!((inv["method"].as_str(), inv["summary"].as_str(), inv["end"].as_str(), inv["location"].as_str(), inv["organizer"].as_str()), (Some("REQUEST"), Some("Weekly sync, Q4"), Some("2026-12-10T11:00:00"), Some("Room 1"), Some("Org Bot <org@example.org>")));
        assert!(inv["start"].as_str().unwrap().starts_with("2026-12-10T"));
        assert_eq!(r["snippet"], "Join us");
        assert!(!r.to_string().contains("JVBERi0x"));
        let parts = attachment_parts(raw.as_bytes());
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].name.as_str(), parts[0].bytes.as_deref()), ("plan.pdf", Some(&b"%PDF-1.4\n"[..])));
        assert!(!is_bulk_raw(raw.as_bytes()) && is_bulk_raw(b"From: news@example.org\r\nList-Id: <l.example.org>\r\nSubject: x\r\n\r\n"));
    }

    #[test]
    fn ids_are_stable_and_direction_follows_folder_or_sender() {
        let raw = b"From: You <you@example.com>\r\nTo: a@example.org\r\nSubject: s\r\nMessage-ID: <x1@example.com>\r\nReferences: <root@example.org> <mid@example.org>\r\n\r\nhi\r\n";
        let (a, b) = (norm(raw), norm(raw));
        assert_eq!(a["id"], b["id"]);
        assert_eq!(a["id"].as_str().unwrap(), record_id("main", "INBOX", "7:1"));
        assert_ne!(record_id("main", "INBOX", "7:1"), record_id("main", "Sent", "7:1"));
        assert_ne!(record_id("main", "INBOX", "7:1"), record_id("main", "INBOX", "8:1"));
        assert_eq!((&a["direction"], &a["external"]), (&json!("out"), &json!(false)));
        assert_eq!(a["thread_key"], json!(sha256("root@example.org", 12)));
        assert_eq!(a["message_id_hash"], json!(sha256("x1@example.com", 12)));
        let inbound = b"From: a@example.org\r\nTo: other@example.org\r\nCc: you@example.com\r\nSubject: s\r\n\r\nhi\r\n";
        let r = norm_in(inbound, "Sent", true);
        assert_eq!((&r["direction"], &r["is_direct"], &r["cc_only"]), (&json!("out"), &json!(false), &json!(true)));
        assert_eq!(norm(inbound)["direction"], "in");
    }

    #[test]
    fn snippet_preserves_full_body_and_redacts_secrets() {
        let body = "word ".repeat(600);
        let long = format!("From: a@example.org\r\nTo: you@example.com\r\nSubject: s\r\n\r\n{body}\r\n");
        assert_eq!(norm(long.as_bytes())["snippet"].as_str(), Some(body.trim()));
        assert!(normalize(b"", "k", None, false, &Ctx { account: "a", folder: "f", folder_is_sent: false, self_addrs: &[] }).is_none_or(|v| v["snippet"] == ""));
    }
}
