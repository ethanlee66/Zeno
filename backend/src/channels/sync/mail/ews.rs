//! Strictly read-only Exchange Web Services (EWS) provider for on-premises Exchange where IMAP is disabled.
//!
//! Transport: [`http::Client`] (one kept-alive HTTP/1.1 connection over rustls, NTLMv2 or Basic). Every request
//! is a SOAP envelope whose operation is checked by [`check_read_only`] before it is sent: only `FindFolder`,
//! `GetFolder`, `FindItem`, `GetItem` and `GetAttachment` may reach the server, so nothing can be created, sent,
//! updated, moved, deleted or marked read (`GetItem` / `GetAttachment` never change `IsRead`).
//!
//! Incremental fetch per folder: `FindItem` (Shallow, `DateTimeReceived >= cursor`, newest first, at most `max`)
//! → `GetItem` in batches with `IncludeMimeContent` → the MIME goes through the shared normalizer. Items above
//! 2 MB are fetched as properties (text body, headers, attachment names / sizes) and turned into a minimal RFC 822
//! message (`partial`); with attachment collection on, their attachments are then read one by one with
//! `GetAttachment` (≤ 20 MB each, by the `AttachmentId` the property call returned). Cursor per folder: `{last_received, ids_at_last}` (hashed ids sharing the newest
//! timestamp, so boundary items are not fetched twice).
use super::{Folder, FolderBatch, MailProvider, RawMessage, http, ntlm};
use crate::base::util::{self, Result, s, sha256};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use roxmltree::{Document, Node};
use serde_json::{Value, json};
use std::collections::HashSet;

const NS_SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const NS_M: &str = "http://schemas.microsoft.com/exchange/services/2006/messages";
const NS_T: &str = "http://schemas.microsoft.com/exchange/services/2006/types";
/// The only EWS operations this client may send.
pub const READ_OPERATIONS: &[&str] = &["FindFolder", "GetFolder", "FindItem", "GetItem", "GetAttachment"];
/// Elements that only appear in mutating requests; refused anywhere in an outgoing envelope (defense in depth).
const FORBIDDEN_ELEMENTS: &[&str] = &["ItemChanges", "SetItemField", "AppendToItemField", "DeleteItemField", "IsRead", "ToFolderId", "SavedItemFolderId", "SendMeetingInvitations"];
const FULL_FETCH_MAX: u64 = 2 * 1024 * 1024;
const GET_BATCH: usize = 20;
const GET_BATCH_BYTES: u64 = 16 * 1024 * 1024;
const FOLDER_PAGE: usize = 500;
const MAX_BOUNDARY_IDS: usize = 200;
pub const THROTTLED: &str = "EWS throttled (ErrorServerBusy)";
const INBOX: &str = "inbox";
const SENT: &str = "sentitems";

pub fn is_throttled(e: &str) -> bool { e.starts_with(THROTTLED) }

fn esc(v: &str) -> String { v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;") }

/// Wraps one operation element in a SOAP envelope (Exchange 2013 schema; accepted by 2013 – 2019).
pub fn envelope(op_xml: &str) -> String {
    format!(r#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="{NS_SOAP}" xmlns:t="{NS_T}" xmlns:m="{NS_M}"><soap:Header><t:RequestServerVersion Version="Exchange2013"/></soap:Header><soap:Body>{op_xml}</soap:Body></soap:Envelope>"#)
}

/// Parses an outgoing envelope and returns its operation name; anything but one allow-listed read operation (or
/// any mutating element) is refused before it reaches the socket.
pub fn check_read_only(xml: &str) -> Result<String> {
    let doc = Document::parse(xml).map_err(|_| "refused malformed EWS request".to_string())?;
    let body = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Body" && n.tag_name().namespace() == Some(NS_SOAP))
        .ok_or("refused EWS request without a SOAP body")?;
    let ops: Vec<Node> = body.children().filter(Node::is_element).collect();
    let [op] = ops.as_slice() else { return Err("refused EWS request: exactly one operation expected".into()) };
    let name = op.tag_name().name();
    if op.tag_name().namespace() != Some(NS_M) || !READ_OPERATIONS.contains(&name) {
        return Err(format!("refused non-read-only EWS operation: {name}"));
    }
    if let Some(bad) = doc.descendants().find(|n| n.is_element() && FORBIDDEN_ELEMENTS.contains(&n.tag_name().name())) {
        return Err(format!("refused EWS request containing `{}`", bad.tag_name().name()));
    }
    Ok(name.to_string())
}

fn folder_ref(raw: &str) -> String {
    if raw == INBOX || raw == SENT || raw == "msgfolderroot" { format!(r#"<t:DistinguishedFolderId Id="{raw}"/>"#) } else { format!(r#"<t:FolderId Id="{}"/>"#, esc(raw)) }
}

fn fields(uris: &[&str]) -> String { uris.iter().map(|u| format!(r#"<t:FieldURI FieldURI="{u}"/>"#)).collect() }

fn item_ids(ids: &[&str]) -> String { ids.iter().map(|i| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect() }

pub fn get_folder_xml(ids: &[&str]) -> String {
    format!(r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}</t:AdditionalProperties></m:FolderShape><m:FolderIds>{}</m:FolderIds></m:GetFolder>"#,
        fields(&["folder:DisplayName", "folder:TotalCount"]), ids.iter().map(|i| folder_ref(i)).collect::<String>())
}

pub fn find_folder_xml(offset: usize) -> String {
    format!(r#"<m:FindFolder Traversal="Deep"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}</t:AdditionalProperties></m:FolderShape><m:IndexedPageFolderView MaxEntriesReturned="{FOLDER_PAGE}" Offset="{offset}" BasePoint="Beginning"/><m:ParentFolderIds>{}</m:ParentFolderIds></m:FindFolder>"#,
        fields(&["folder:DisplayName", "folder:FolderClass", "folder:TotalCount"]), folder_ref("msgfolderroot"))
}

/// Newest-first item ids / receive times / sizes received at or after `since` (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn find_item_xml(folder: &str, since: &str, max: usize) -> String {
    format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}</t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{max}" Offset="0" BasePoint="Beginning"/><m:Restriction><t:IsGreaterThanOrEqualTo><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsGreaterThanOrEqualTo></m:Restriction><m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{}</m:ParentFolderIds></m:FindItem>"#,
        fields(&["item:DateTimeReceived", "item:Size"]), esc(since), folder_ref(folder))
}

/// Newest-first item ids / receive times / sizes within `[since, until]` (`YYYY-MM-DDTHH:MM:SSZ`), for exact legacy record lookup.
pub fn find_item_window_xml(folder: &str, since: &str, until: &str, max: usize) -> String {
    format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}</t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{max}" Offset="0" BasePoint="Beginning"/><m:Restriction><t:And><t:IsGreaterThanOrEqualTo><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsGreaterThanOrEqualTo><t:IsLessThanOrEqualTo><t:FieldURI FieldURI="item:DateTimeReceived"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsLessThanOrEqualTo></t:And></m:Restriction><m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{}</m:ParentFolderIds></m:FindItem>"#,
        fields(&["item:DateTimeReceived", "item:Size"]), esc(since), esc(until), folder_ref(folder))
}

pub fn get_item_mime_xml(ids: &[&str]) -> String {
    format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:IncludeMimeContent>true</t:IncludeMimeContent></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#, item_ids(ids))
}

/// Oversized items: text body and the headers the normalizer needs, never the MIME or attachment contents.
pub fn get_item_props_xml(ids: &[&str]) -> String {
    format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:IncludeMimeContent>false</t:IncludeMimeContent><t:BodyType>Text</t:BodyType><t:AdditionalProperties>{}</t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#,
        fields(&["item:Subject", "message:From", "message:ToRecipients", "message:CcRecipients", "item:DateTimeReceived", "item:DateTimeSent",
            "item:HasAttachments", "item:Attachments", "message:InternetMessageId", "item:InReplyTo", "message:References", "item:Body"]), item_ids(ids))
}

/// One attachment's content (`FileAttachment` → `Content`; `ItemAttachment` → the embedded item's MIME).
pub fn get_attachment_xml(id: &str) -> String {
    format!(r#"<m:GetAttachment><m:AttachmentShape><t:IncludeMimeContent>true</t:IncludeMimeContent></m:AttachmentShape><m:AttachmentIds><t:AttachmentId Id="{}"/></m:AttachmentIds></m:GetAttachment>"#, esc(id))
}

/// GetAttachment → decoded bytes of the first attachment (file content, or MIME of an attached item).
pub fn parse_get_attachment(body: &str) -> Result<Vec<u8>> {
    let doc = parse(body)?;
    let msg = messages(&doc).into_iter().next().ok_or("EWS GetAttachment returned no response")??;
    let att = child(msg, "Attachments").and_then(|a| a.children().find(Node::is_element)).ok_or("EWS GetAttachment returned no attachment")?;
    let b64 = child(att, "Content").or_else(|| att.descendants().find(|n| n.is_element() && n.tag_name().name() == "MimeContent"))
        .and_then(|n| n.text()).ok_or("EWS attachment has no content")?;
    super::imap::decode_section(b64.as_bytes(), "base64").ok_or_else(|| "EWS attachment content is not base64".into())
}

/// Meeting requests whose MIME carries no `text/calendar`: start / end / location / organizer as properties.
pub fn get_item_meeting_xml(ids: &[&str]) -> String {
    format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}</t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#,
        fields(&["item:Subject", "calendar:Start", "calendar:End", "calendar:Location", "calendar:Organizer"]), item_ids(ids))
}

// ---- Response parsing -------------------------------------------------------------------------------------------

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> { n.children().find(|c| c.is_element() && c.tag_name().name() == name) }
fn text(n: Option<Node<'_, '_>>) -> String { n.and_then(|n| n.text()).unwrap_or("").trim().to_string() }
fn utc(v: &str) -> Option<DateTime<Utc>> { DateTime::parse_from_rfc3339(v.trim()).ok().map(|d| d.with_timezone(&Utc)) }
pub fn utc_str(d: DateTime<Utc>) -> String { d.format("%Y-%m-%dT%H:%M:%SZ").to_string() }

fn backoff_ms(n: Node<'_, '_>) -> Option<u64> {
    n.descendants().find(|v| v.is_element() && v.tag_name().name() == "Value" && v.attribute("Name") == Some("BackOffMilliseconds"))
        .and_then(|v| v.text()?.trim().parse().ok())
}

fn ews_error(code: &str, msg: &str, backoff: Option<u64>) -> String {
    if code == "ErrorServerBusy" { return format!("{THROTTLED}; retry after {} s", backoff.unwrap_or(0).div_ceil(1000)); }
    let code = if code.is_empty() { "error" } else { code };
    format!("EWS {code}: {}", util::clip(msg, 160))
}

/// Parses a response body; SOAP faults (schema errors, throttling) become errors.
pub fn parse(body: &str) -> Result<Document<'_>> {
    let doc = Document::parse(body).map_err(|e| format!("EWS returned invalid XML: {}", util::clip(&e.to_string(), 80)))?;
    if let Some(f) = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Fault") {
        let code = f.descendants().find(|n| n.is_element() && n.tag_name().name() == "ResponseCode").and_then(|n| n.text()).unwrap_or("").trim().to_string();
        let msg = text(f.descendants().find(|n| n.is_element() && (n.tag_name().name() == "faultstring" || n.tag_name().name() == "Message")));
        return Err(ews_error(&code, &msg, backoff_ms(f)));
    }
    Ok(doc)
}

/// `*ResponseMessage` elements in order, each `Ok(node)` or the EWS error it reports.
fn messages<'a, 'i>(doc: &'a Document<'i>) -> Vec<Result<Node<'a, 'i>>> {
    doc.descendants().filter(|n| n.is_element() && n.tag_name().name().ends_with("ResponseMessage") && n.attribute("ResponseClass").is_some()).map(|n| {
        let code = text(child(n, "ResponseCode"));
        if n.attribute("ResponseClass") == Some("Success") || code == "NoError" { Ok(n) } else { Err(ews_error(&code, &text(child(n, "MessageText")), backoff_ms(n))) }
    }).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FolderInfo { pub id: String, pub name: String, pub total: u64, pub class: String }

fn folder_info(n: Node<'_, '_>) -> FolderInfo {
    FolderInfo {
        id: child(n, "FolderId").and_then(|f| f.attribute("Id")).unwrap_or("").to_string(),
        name: text(child(n, "DisplayName")), total: text(child(n, "TotalCount")).parse().unwrap_or(0), class: text(child(n, "FolderClass")),
    }
}

pub fn parse_get_folder(body: &str) -> Result<Vec<Result<FolderInfo>>> {
    let doc = parse(body)?;
    Ok(messages(&doc).into_iter().map(|m| m.and_then(|n| child(n, "Folders").and_then(|f| f.children().find(Node::is_element)).map(folder_info).ok_or_else(|| "EWS GetFolder returned no folder".into()))).collect())
}

/// Mail folders (`Folder`, class `IPF.Note*`) of one FindFolder page, plus whether the page is the last.
pub fn parse_find_folder(body: &str) -> Result<(Vec<FolderInfo>, bool)> {
    let doc = parse(body)?;
    let msg = messages(&doc).into_iter().next().ok_or("EWS FindFolder returned no response")??;
    let root = child(msg, "RootFolder").ok_or("EWS FindFolder returned no RootFolder")?;
    let last = root.attribute("IncludesLastItemInRange") != Some("false");
    let list = child(root, "Folders").map(|f| f.children().filter(|c| c.is_element() && c.tag_name().name() == "Folder").map(folder_info)
        .filter(|f| !f.id.is_empty() && (f.class.is_empty() || f.class.starts_with("IPF.Note"))).collect()).unwrap_or_default();
    Ok((list, last))
}

#[derive(Clone, Debug, PartialEq)]
pub struct ItemRef { pub id: String, pub received: Option<DateTime<Utc>>, pub size: u64 }

/// FindItem page → (items, TotalItemsInView).
pub fn parse_find_item(body: &str) -> Result<(Vec<ItemRef>, u64)> {
    let doc = parse(body)?;
    let msg = messages(&doc).into_iter().next().ok_or("EWS FindItem returned no response")??;
    let root = child(msg, "RootFolder").ok_or("EWS FindItem returned no RootFolder")?;
    let items: Vec<ItemRef> = child(root, "Items").map(|it| it.children().filter(Node::is_element).filter_map(|c| Some(ItemRef {
        id: child(c, "ItemId")?.attribute("Id")?.to_string(),
        received: utc(&text(child(c, "DateTimeReceived"))),
        size: text(child(c, "Size")).parse().unwrap_or(0),
    })).collect()).unwrap_or_default();
    let total = root.attribute("TotalItemsInView").and_then(|t| t.parse().ok()).unwrap_or(items.len() as u64);
    Ok((items, total))
}

/// Display name + SMTP address; non-SMTP routing (Exchange `EX` legacy DNs) yields an empty address.
pub type Mailbox = (String, String);

fn mailbox(n: Node<'_, '_>) -> Mailbox {
    let addr = text(child(n, "EmailAddress"));
    let routing = text(child(n, "RoutingType"));
    let smtp = addr.contains('@') && (routing.is_empty() || routing.eq_ignore_ascii_case("SMTP"));
    (text(child(n, "Name")), if smtp { addr.to_ascii_lowercase() } else { String::new() })
}

fn mailboxes(n: Option<Node<'_, '_>>) -> Vec<Mailbox> {
    n.map(|n| n.children().filter(|c| c.is_element() && c.tag_name().name() == "Mailbox").map(mailbox).collect()).unwrap_or_default()
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    /// Element name: `Message`, `MeetingRequest`, `MeetingCancellation`, …
    pub kind: String,
    pub id: String,
    pub mime: Option<Vec<u8>>,
    pub subject: String,
    pub from: Option<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub received: Option<DateTime<Utc>>,
    pub sent: Option<DateTime<Utc>>,
    pub attachments: Vec<(String, u64)>,
    /// `AttachmentId` per entry of `attachments` (empty when the server sent none).
    pub attachment_ids: Vec<String>,
    pub internet_message_id: String,
    pub in_reply_to: String,
    pub references: String,
    pub body: String,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub location: String,
    pub organizer: Option<Mailbox>,
}

fn item(c: Node<'_, '_>) -> Item {
    let one = |name: &str| child(c, name).and_then(|f| child(f, "Mailbox")).map(mailbox);
    Item {
        kind: c.tag_name().name().to_string(),
        id: child(c, "ItemId").and_then(|i| i.attribute("Id")).unwrap_or("").to_string(),
        mime: child(c, "MimeContent").and_then(|m| m.text()).and_then(|t| B64.decode(t.split_whitespace().collect::<String>()).ok()),
        subject: text(child(c, "Subject")),
        from: one("From"), organizer: one("Organizer"),
        to: mailboxes(child(c, "ToRecipients")), cc: mailboxes(child(c, "CcRecipients")),
        received: utc(&text(child(c, "DateTimeReceived"))), sent: utc(&text(child(c, "DateTimeSent"))),
        attachments: child(c, "Attachments").map(|a| a.children().filter(Node::is_element).map(|a| (text(child(a, "Name")), text(child(a, "Size")).parse().unwrap_or(0))).collect()).unwrap_or_default(),
        attachment_ids: child(c, "Attachments").map(|a| a.children().filter(Node::is_element).map(|a| child(a, "AttachmentId").and_then(|i| i.attribute("Id")).unwrap_or("").to_string()).collect()).unwrap_or_default(),
        internet_message_id: text(child(c, "InternetMessageId")), in_reply_to: text(child(c, "InReplyTo")), references: text(child(c, "References")),
        body: text(child(c, "Body")),
        start: utc(&text(child(c, "Start"))), end: utc(&text(child(c, "End"))), location: text(child(c, "Location")),
    }
}

/// GetItem → one result per requested id, in request order.
pub fn parse_get_item(body: &str) -> Result<Vec<Result<Item>>> {
    let doc = parse(body)?;
    Ok(messages(&doc).into_iter().map(|m| m.and_then(|n| child(n, "Items").and_then(|i| i.children().find(Node::is_element)).map(item).ok_or_else(|| "EWS GetItem returned no item".into()))).collect())
}

// ---- Synthesized MIME for oversized items -----------------------------------------------------------------------

fn enc_word(v: &str) -> String { format!("=?UTF-8?B?{}?=", B64.encode(v.replace(['\r', '\n'], " "))) }

fn header_safe(v: &str) -> String { v.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string() }

fn addr_header(list: &[Mailbox]) -> String {
    list.iter().filter_map(|(name, addr)| {
        let addr = header_safe(addr);
        let addr = (!addr.contains([' ', '<', '>', ',', ';', '"']) && addr.contains('@')).then_some(addr);
        match (name.trim().is_empty(), addr) {
            (true, Some(a)) => Some(format!("<{a}>")),
            (false, Some(a)) => Some(format!("{} <{a}>", enc_word(name.trim()))),
            (false, None) => Some(format!("{} <>", enc_word(name.trim()))),
            (true, None) => None,
        }
    }).collect::<Vec<_>>().join(", ")
}

/// A minimal RFC 822 message (headers + capped plain-text body) built from item properties.
pub fn synth_mime(it: &Item) -> Vec<u8> {
    let mut h = String::new();
    let mut push = |k: &str, v: String| if !v.trim().is_empty() { h.push_str(&format!("{k}: {v}\r\n")); };
    push("From", addr_header(it.from.as_slice()));
    push("To", addr_header(&it.to));
    push("Cc", addr_header(&it.cc));
    if !it.subject.is_empty() { push("Subject", enc_word(&it.subject)); }
    push("Date", it.sent.or(it.received).map(|d| d.to_rfc2822()).unwrap_or_default());
    push("Message-ID", header_safe(&it.internet_message_id));
    push("In-Reply-To", header_safe(&it.in_reply_to));
    push("References", header_safe(&it.references));
    h.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n");
    let b64 = B64.encode(it.body.as_bytes());
    let mut out = h.into_bytes();
    for chunk in b64.as_bytes().chunks(76) { out.extend_from_slice(chunk); out.extend_from_slice(b"\r\n"); }
    out
}

fn has_calendar(mime: &[u8]) -> bool { mime.windows(13).any(|w| w.eq_ignore_ascii_case(b"text/calendar")) }

fn is_meeting(kind: &str) -> bool { matches!(kind, "MeetingRequest" | "MeetingCancellation") }

fn local(d: Option<DateTime<Utc>>) -> String { d.map(|d| d.with_timezone(&Local).to_rfc3339_opts(chrono::SecondsFormat::Secs, false)).unwrap_or_default() }

/// Invite record (same shape as `normalize::parse_ics`) from meeting properties.
pub fn invite(it: &Item) -> Value {
    let organizer = it.organizer.as_ref().map(|(n, a)| match (n.is_empty(), a.is_empty()) { (false, false) => format!("{n} <{a}>"), (true, _) => a.clone(), _ => n.clone() }).unwrap_or_default();
    json!({
        "method": if it.kind == "MeetingCancellation" { "CANCEL" } else { "REQUEST" },
        "summary": util::clip(&it.subject, 200), "start": local(it.start), "end": local(it.end),
        "location": util::clip(&it.location, 200), "organizer": organizer,
    })
}

/// Stable message key / boundary id: hash of the EWS ItemId (never the ChangeKey, which changes on every edit).
pub fn item_key(id: &str) -> String { sha256(id, 24) }

// ---- Provider -----------------------------------------------------------------------------------------------------

/// Endpoint from `ews_url` (https only) or `https://{host}/EWS/Exchange.asmx`: `(host, port, Host header, path)`.
pub fn endpoint(cfg: &Value) -> Result<(String, u16, String, String)> {
    let raw = s(&cfg["ews_url"]).trim().to_string();
    let url = if raw.is_empty() {
        let host = s(&cfg["host"]);
        let host = host.trim().trim_start_matches("https://").trim_end_matches('/');
        if host.is_empty() { return Err("EWS account needs `ews_url` or `host`".into()); }
        format!("https://{host}/EWS/Exchange.asmx")
    } else { raw };
    let u = url::Url::parse(&url).map_err(|_| "invalid `ews_url`".to_string())?;
    if u.scheme() != "https" { return Err("`ews_url` must use https".into()); }
    if !u.username().is_empty() || u.password().is_some() { return Err("`ews_url` must not contain credentials".into()); }
    let host = u.host_str().filter(|h| !h.is_empty()).ok_or("`ews_url` has no host")?.to_string();
    let port = u.port().unwrap_or(443);
    let host_header = if u.port().is_some() { format!("{host}:{port}") } else { host.clone() };
    let path = match u.query() { Some(q) => format!("{}?{q}", u.path()), None => u.path().to_string() };
    Ok((host, port, host_header, path))
}

/// Opens an authenticated EWS session (NTLM by default, `auth: "basic"` optional) and loads Inbox / Sent Items.
pub fn connect(cfg: &Value, secret: &str) -> Result<EwsProvider> {
    let (host, port, host_header, path) = endpoint(cfg)?;
    let user = s(&cfg["username"]).trim().to_string();
    if user.is_empty() { return Err("mail account missing `username`".into()); }
    let auth = match s(&cfg["auth"]).trim().to_ascii_lowercase().as_str() {
        "" | "ntlm" => http::Auth::Ntlm(ntlm::Credentials::parse(&user, secret)),
        "basic" => http::Auth::basic(&user, secret),
        other => return Err(format!("unsupported EWS auth `{other}` (ntlm / basic)")),
    };
    EwsProvider::open(http::Client::new(host_header, path, auth, http::tls_connector(host, port)), cfg)
}

pub struct EwsProvider {
    client: http::Client,
    configured_folders: bool,
    pub inbox: FolderInfo,
    pub sent: Option<FolderInfo>,
    known: HashSet<String>,
    /// Set after ErrorServerBusy: the rest of this run is skipped gracefully.
    throttled: Option<String>,
    /// Read attachments of oversized items with GetAttachment (attachment collection on).
    attachments: bool,
}

impl EwsProvider {
    /// Authenticates (first request) and reads Inbox / Sent Items via GetFolder.
    pub fn open(client: http::Client, cfg: &Value) -> Result<Self> {
        let mut p = Self {
            client, configured_folders: super::arr(&cfg["folders"]).iter().any(|f| !s(f).trim().is_empty()),
            inbox: FolderInfo::default(), sent: None, known: [INBOX, SENT].iter().map(|f| f.to_string()).collect(), throttled: None,
            attachments: false,
        };
        let body = p.call(&get_folder_xml(&[INBOX, SENT]))?;
        let mut res = parse_get_folder(&body)?.into_iter();
        p.inbox = res.next().ok_or("EWS GetFolder returned no inbox")??;
        p.sent = res.next().and_then(|r| r.ok());
        Ok(p)
    }

    pub fn connections(&self) -> usize { self.client.connections }

    /// Builds the envelope, enforces the read-only allow-list, POSTs it and maps HTTP / SOAP errors.
    fn call(&mut self, op_xml: &str) -> Result<String> {
        let xml = envelope(op_xml);
        check_read_only(&xml)?;
        let resp = self.client.post(xml.as_bytes())?;
        let body = String::from_utf8_lossy(&resp.body).into_owned();
        match resp.status {
            200 => Ok(body),
            503 => Err(format!("{THROTTLED}; HTTP 503")),
            500 => Err(parse(&body).err().unwrap_or_else(|| "EWS HTTP 500".into())),
            st => Err(format!("EWS HTTP {st}")),
        }
    }

    /// GetItem in batches (≤ 20 items, ≤ 16 MB): MIME for normal items, synthesized MIME for oversized ones, then
    /// meeting properties for meeting items without a `text/calendar` part. Returns (messages, warnings, throttle
    /// error that stopped the run early).
    fn fetch_items(&mut self, refs: &[ItemRef]) -> Result<(Vec<RawMessage>, Vec<String>, Option<String>)> {
        let (mut out, mut warnings, mut meetings): (Vec<RawMessage>, Vec<String>, Vec<(usize, String)>) = (vec![], vec![], vec![]);
        for (oversized, batch) in get_batches(refs) {
            let ids: Vec<&str> = batch.iter().map(|r| r.id.as_str()).collect();
            let xml = if oversized { get_item_props_xml(&ids) } else { get_item_mime_xml(&ids) };
            let results = match self.call(&xml).and_then(|b| parse_get_item(&b)) {
                Ok(r) => r,
                Err(e) if is_throttled(&e) => return Ok((out, warnings, Some(e))),
                Err(e) => return Err(e),
            };
            if results.len() != batch.len() { warnings.push(format!("GetItem returned {} of {} items", results.len(), batch.len())); }
            for (r, res) in batch.iter().zip(results) {
                let mut it = match res {
                    Ok(it) => it,
                    Err(e) if is_throttled(&e) => return Ok((out, warnings, Some(e))),
                    Err(e) => { warnings.push(format!("item skipped: {e}")); continue }
                };
                let (raw, extra) = match (oversized, it.mime.take()) {
                    (false, Some(m)) => (m, Value::Null),
                    (false, None) => { warnings.push("item without MIME content skipped".into()); continue }
                    (true, _) => {
                        let att: Vec<Value> = it.attachments.iter().take(20).map(|(n, sz)| json!({"name": util::clip(if n.is_empty() { "未命名附件" } else { n }, 120), "size": sz})).collect();
                        (synth_mime(&it), json!({"attachments": att}))
                    }
                };
                let attachments = if oversized && self.attachments { self.fetch_attachments(&it) } else { vec![] };
                if is_meeting(&it.kind) && !has_calendar(&raw) { meetings.push((out.len(), r.id.clone())); }
                out.push(RawMessage {
                    uid: out.len() as u32 + 1, key: item_key(&r.id), size: r.size, partial: oversized, extra, attachments,
                    internal_date: r.received.or(it.received).map(|d| d.format("%d-%b-%Y %H:%M:%S +0000").to_string()), raw,
                    item_id: Some(r.id.clone()),
                });
            }
        }
        for chunk in meetings.chunks(GET_BATCH) {
            let ids: Vec<&str> = chunk.iter().map(|(_, id)| id.as_str()).collect();
            match self.call(&get_item_meeting_xml(&ids)).and_then(|b| parse_get_item(&b)) {
                Ok(results) => for ((idx, _), res) in chunk.iter().zip(results) {
                    match res {
                        Ok(it) if it.start.is_some() => {
                            let m = &mut out[*idx];
                            if !m.extra.is_object() { m.extra = json!({}); }
                            m.extra["invites"] = json!([invite(&it)]);
                        }
                        Ok(_) => {}
                        Err(e) => warnings.push(format!("meeting details skipped: {e}")),
                    }
                },
                Err(e) if is_throttled(&e) => return Ok((out, warnings, Some(e))),
                Err(e) => warnings.push(format!("meeting details skipped: {e}")),
            }
        }
        Ok((out, warnings, None))
    }
}

impl EwsProvider {
    /// Attachments of one oversized item, one `GetAttachment` each: ≤ 10 per message, without an arbitrary
    /// per-file byte cap; failures are listed by name. Throttling stops attachment reads for the rest of the run.
    fn fetch_attachments(&mut self, it: &Item) -> Vec<crate::data::attachment_store::Part> {
        use crate::data::attachment_store::{MAX_PER_MESSAGE, Part, REASON_NOT_FOUND, REASON_OVER_LIMIT};
        let mut out = vec![];
        for (i, (name, size)) in it.attachments.iter().take(super::normalize::MAX_ATTACHMENTS).enumerate() {
            let name = if name.is_empty() { "未命名附件" } else { name.as_str() };
            let id = it.attachment_ids.get(i).map(String::as_str).unwrap_or("");
            if i >= MAX_PER_MESSAGE { out.push(Part::missing(name, *size, REASON_OVER_LIMIT)); continue; }
            if id.is_empty() || self.throttled.is_some() { out.push(Part::missing(name, *size, REASON_NOT_FOUND)); continue; }
            match self.call(&get_attachment_xml(id)).and_then(|b| parse_get_attachment(&b)) {
                Ok(bytes) => out.push(Part::fetched(name, bytes)),
                Err(e) => {
                    if is_throttled(&e) { self.throttled = Some(e); }
                    out.push(Part::missing(name, *size, REASON_NOT_FOUND));
                }
            }
        }
        out
    }
}

/// GetItem batches as `(oversized, items)`: normal items grouped by count and total size, oversized ones by count.
fn get_batches(refs: &[ItemRef]) -> Vec<(bool, Vec<&ItemRef>)> {
    let (small, large): (Vec<&ItemRef>, Vec<&ItemRef>) = refs.iter().partition(|r| r.size <= FULL_FETCH_MAX);
    let mut batches: Vec<(bool, Vec<&ItemRef>)> = vec![];
    let (mut cur, mut bytes): (Vec<&ItemRef>, u64) = (vec![], 0);
    for r in small {
        if !cur.is_empty() && (cur.len() >= GET_BATCH || bytes + r.size > GET_BATCH_BYTES) { batches.push((false, std::mem::take(&mut cur))); bytes = 0; }
        bytes += r.size;
        cur.push(r);
    }
    if !cur.is_empty() { batches.push((false, cur)); }
    batches.extend(large.chunks(GET_BATCH).map(|c| (true, c.to_vec())));
    batches
}

fn parse_cursor(c: &Value) -> Option<(DateTime<Utc>, Vec<String>)> {
    let last = utc(c["last_received"].as_str()?)?;
    Some((last, super::arr(&c["ids_at_last"]).iter().map(s).filter(|i| !i.is_empty()).collect()))
}

impl MailProvider for EwsProvider {
    fn folders(&mut self) -> Result<Vec<Folder>> {
        let mut out = vec![Folder { raw: INBOX.into(), name: "Inbox".into(), is_sent: false }];
        if self.sent.is_some() { out.push(Folder { raw: SENT.into(), name: "Sent Items".into(), is_sent: true }); }
        if self.configured_folders {
            let sent_id = self.sent.as_ref().map(|f| f.id.clone());
            let mut offset = 0;
            for _ in 0..10 {
                let (page, last) = parse_find_folder(&self.call(&find_folder_xml(offset))?)?;
                offset += page.len();
                let empty = page.is_empty();
                out.extend(page.into_iter().map(|f| Folder { is_sent: sent_id.as_deref() == Some(f.id.as_str()), raw: f.id, name: f.name }));
                if last || empty { break; }
            }
        }
        self.known = out.iter().map(|f| f.raw.clone()).collect();
        Ok(out)
    }

    fn fetch_new(&mut self, folder: &Folder, cursor: &Value, since: NaiveDate, max: usize) -> Result<FolderBatch> {
        let unchanged = |messages: Vec<RawMessage>, warnings: Vec<String>| FolderBatch { messages, cursor: cursor.clone(), truncated: 0, reset: false, warnings };
        if let Some(t) = &self.throttled { return Ok(unchanged(vec![], vec![format!("skipped this run: {t}")])); }
        if !self.known.contains(&folder.raw) { return Err(format!("folder not found on the server: {}", folder.name)); }
        let prev = parse_cursor(cursor);
        let floor = prev.as_ref().map(|(t, _)| *t).unwrap_or_else(|| {
            let midnight = since.and_hms_opt(0, 0, 0).expect("valid time");
            Local.from_local_datetime(&midnight).earliest().map(|d| d.with_timezone(&Utc)).unwrap_or_else(|| Utc.from_utc_datetime(&midnight))
        });
        let boundary: HashSet<String> = prev.as_ref().map(|(_, ids)| ids.iter().cloned().collect()).unwrap_or_default();
        let body = match self.call(&find_item_xml(&folder.raw, &utc_str(floor), max + boundary.len())) {
            Ok(b) => b,
            Err(e) if is_throttled(&e) => { self.throttled = Some(e.clone()); return Ok(unchanged(vec![], vec![e])); }
            Err(e) => return Err(e),
        };
        let (refs, total) = parse_find_item(&body)?;
        let returned = refs.len();
        let mut fresh: Vec<ItemRef> = refs.into_iter().filter(|r| !boundary.contains(&item_key(&r.id))).collect();
        let boundary_hits = returned - fresh.len();
        fresh.sort_by_key(|r| std::cmp::Reverse(r.received));
        let truncated = fresh.len().saturating_sub(max) + (total as usize).saturating_sub(returned).saturating_sub(boundary.len() - boundary_hits);
        fresh.truncate(max);
        let (mut messages, mut warnings, throttle) = self.fetch_items(&fresh)?;
        for (i, m) in messages.iter_mut().enumerate() { m.uid = i as u32 + 1; }
        if let Some(e) = throttle {
            // Keep what was fetched (records dedupe by id) but do not advance the cursor past unfetched items.
            self.throttled = Some(e.clone());
            warnings.push(e);
            return Ok(unchanged(messages, warnings));
        }
        let next = match fresh.iter().filter_map(|r| r.received).max() {
            None => cursor.clone(),
            Some(newest) => {
                let mut ids: Vec<String> = fresh.iter().filter(|r| r.received == Some(newest)).map(|r| item_key(&r.id)).collect();
                if prev.as_ref().is_some_and(|(t, _)| *t == newest) { ids.extend(boundary.iter().cloned()); }
                ids.sort();
                ids.dedup();
                ids.truncate(MAX_BOUNDARY_IDS);
                json!({"last_received": utc_str(newest), "ids_at_last": ids})
            }
        };
        Ok(FolderBatch { messages, cursor: next, truncated, reset: false, warnings })
    }

    fn close(&mut self) { self.client.close(); }

    fn set_attachment_fetch(&mut self, on: bool) { self.attachments = on; }

    fn fetch_message_attachments(&mut self, rec: &Value) -> Result<Vec<crate::data::attachment_store::Part>> {
        let sid = s(&rec["id"]).trim().to_string();
        let account = s(&rec["account"]).trim().to_string();
        let folder_name = s(&rec["folder"]).trim().to_string();
        if sid.is_empty() {
            return Err("邮件记录缺少 id，无法定位服务器邮件".into());
        }
        let pref = &rec["provider_ref"];
        let mut item_id = s(&pref["item_id"]).trim().to_string();
        if item_id.is_empty() {
            if folder_name.is_empty() {
                return Err("邮件记录缺少 folder，无法定位服务器邮件".into());
            }
            let mut folder_raw = s(&pref["folder_raw"]).trim().to_string();
            if folder_raw.is_empty() {
                if folder_name.eq_ignore_ascii_case("Inbox") || folder_name == self.inbox.name {
                    folder_raw = INBOX.into();
                } else if folder_name.eq_ignore_ascii_case("Sent Items")
                    || self.sent.as_ref().is_some_and(|sf| sf.name == folder_name)
                {
                    folder_raw = SENT.into();
                } else {
                    let prev = self.configured_folders;
                    self.configured_folders = true;
                    let all = self.folders()?;
                    self.configured_folders = prev;
                    if let Some(found) = all.iter().find(|f| f.name == folder_name || f.raw == folder_name) {
                        folder_raw = found.raw.clone();
                    }
                }
            }
            if folder_raw.is_empty() {
                return Err(format!("Exchange 上未找到文件夹 `{folder_name}`"));
            }
            let parsed_dt = utc(&s(&rec["date"]));
            let queries: Vec<String> = match parsed_dt {
                Some(dt) => vec![
                    find_item_window_xml(&folder_raw, &utc_str(dt - chrono::Duration::days(2)), &utc_str(dt + chrono::Duration::days(2)), 200),
                    find_item_window_xml(&folder_raw, &utc_str(dt - chrono::Duration::days(14)), &utc_str(dt + chrono::Duration::days(14)), 500),
                ],
                None => vec![find_item_xml(&folder_raw, &utc_str(Utc::now() - chrono::Duration::days(31)), 500)],
            };
            for xml in queries {
                let (refs, _) = parse_find_item(&self.call(&xml)?)?;
                if let Some(found) = refs.into_iter().find(|r| {
                    super::normalize::record_id(&account, &folder_name, &item_key(&r.id)) == sid
                }) {
                    item_id = found.id;
                    break;
                }
            }
        }
        if item_id.is_empty() {
            return Err("Exchange 服务器上未找到该邮件（可能已被移动或删除）".into());
        }
        let got = parse_get_item(&self.call(&get_item_props_xml(&[&item_id]))?)?
            .into_iter()
            .next()
            .ok_or("EWS GetItem returned no item")??;
        Ok(self.fetch_attachments(&got))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base::tls::Io, channels::sync::mail::normalize};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::{Arc, Mutex},
    };

    const PASSWORD: &str = "s3cret-Pa55";

    fn resp_doc(inner: &str) -> String {
        format!(r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="{NS_SOAP}"><s:Header><h:ServerVersionInfo xmlns:h="{NS_T}" MajorVersion="15" MinorVersion="1"/></s:Header><s:Body><m:Resp xmlns:m="{NS_M}" xmlns:t="{NS_T}"><m:ResponseMessages>{inner}</m:ResponseMessages></m:Resp></s:Body></s:Envelope>"#)
    }
    fn ok_msg(kind: &str, inner: &str) -> String { format!(r#"<m:{kind}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode>{inner}</m:{kind}ResponseMessage>"#) }
    fn err_msg(kind: &str, code: &str) -> String { format!(r#"<m:{kind}ResponseMessage ResponseClass="Error"><m:MessageText>denied</m:MessageText><m:ResponseCode>{code}</m:ResponseCode><m:DescriptiveLinkKey>0</m:DescriptiveLinkKey></m:{kind}ResponseMessage>"#) }
    fn busy_fault() -> String {
        format!(r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="{NS_SOAP}"><s:Body><s:Fault><faultcode xmlns:a="{NS_T}">a:ErrorServerBusy</faultcode><faultstring xml:lang="en-US">The server cannot service this request right now. Try again later.</faultstring><detail><e:ResponseCode xmlns:e="{NS_T}">ErrorServerBusy</e:ResponseCode><e:Message xmlns:e="{NS_T}">The server cannot service this request right now. Try again later.</e:Message><t:MessageXml xmlns:t="{NS_T}"><t:Value Name="BackOffMilliseconds">29000</t:Value></t:MessageXml></detail></s:Fault></s:Body></s:Envelope>"#)
    }
    fn get_folder_resp() -> String {
        resp_doc(&[("AAMkInbox=", "Inbox", 42), ("AAMkSent=", "Sent Items", 7)].iter().map(|(id, n, t)| ok_msg("GetFolder", &format!(r#"<m:Folders><t:Folder><t:FolderId Id="{id}" ChangeKey="AQ"/><t:DisplayName>{n}</t:DisplayName><t:TotalCount>{t}</t:TotalCount></t:Folder></m:Folders>"#))).collect::<String>())
    }
    fn find_item_resp(items: &[(&str, &str, DateTime<Utc>, u64)], total: usize) -> String {
        let list: String = items.iter().map(|(kind, id, t, size)| format!(r#"<t:{kind}><t:ItemId Id="{id}" ChangeKey="CQ"/><t:DateTimeReceived>{}</t:DateTimeReceived><t:Size>{size}</t:Size></t:{kind}>"#, utc_str(*t))).collect();
        resp_doc(&ok_msg("FindItem", &format!(r#"<m:RootFolder IndexedPagingOffset="{0}" TotalItemsInView="{total}" IncludesLastItemInRange="true"><t:Items>{list}</t:Items></m:RootFolder>"#, items.len())))
    }
    fn mime_item(kind: &str, id: &str, mime: &str) -> String {
        ok_msg("GetItem", &format!(r#"<m:Items><t:{kind}><t:MimeContent CharacterSet="UTF-8">{}</t:MimeContent><t:ItemId Id="{id}" ChangeKey="CQ"/></t:{kind}></m:Items>"#, B64.encode(mime)))
    }

    /// Meeting request MIME as Exchange emits it: alternative text/html + base64 text/calendar with a quoted TZID
    /// containing a colon.
    fn meeting_mime(when: DateTime<Utc>) -> String {
        let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nPRODID:Microsoft Exchange Server 2010\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\nTZID:China Standard Time\r\nBEGIN:STANDARD\r\nDTSTART:16010101T000000\r\nTZOFFSETFROM:+0800\r\nTZOFFSETTO:+0800\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nORGANIZER;CN=Org Person:mailto:org@example.com\r\nATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE;CN=You:mailto:you@example.com\r\nSUMMARY;LANGUAGE=zh-CN:项目周会\r\nDTSTART;TZID=\"(UTC+08:00) Beijing, Chongqing, Hong Kong, Urumqi\":20261210T100000\r\nDTEND;TZID=\"(UTC+08:00) Beijing, Chongqing, Hong Kong, Urumqi\":20261210T110000\r\nUID:040000008200E00074C5B7101A82E008\r\nLOCATION;LANGUAGE=zh-CN:Room 3\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        format!("From: Org Person <org@example.com>\r\nTo: You <you@example.com>\r\nSubject: =?utf-8?B?{}?=\r\nDate: {}\r\nMessage-ID: <meet1@example.com>\r\nContent-Type: multipart/alternative; boundary=\"_000_\"\r\nMIME-Version: 1.0\r\n\r\n--_000_\r\nContent-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--_000_\r\nContent-Type: text/calendar; charset=\"utf-8\"; method=REQUEST\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--_000_--\r\n",
            B64.encode("项目周会"), when.to_rfc2822(), B64.encode("请参加本周项目周会。"), B64.encode(ics))
    }

    #[test]
    fn allow_list_refuses_everything_but_read_operations() {
        for op in [get_folder_xml(&[INBOX, SENT]), find_folder_xml(0), find_item_xml(INBOX, "2026-12-01T00:00:00Z", 10), get_item_mime_xml(&["a"]), get_item_props_xml(&["a"]), get_item_meeting_xml(&["a"]), get_attachment_xml("AAMkAtt=")] {
            let xml = envelope(&op);
            assert!(check_read_only(&xml).is_ok(), "{op}");
            assert!(!xml.contains("IsRead") && !xml.contains("ItemChanges"));
        }
        for bad in ["CreateItem", "SendItem", "UpdateItem", "DeleteItem", "MoveItem", "CopyItem", "MarkAsJunk", "MarkAllItemsAsRead", "EmptyFolder", "CreateFolder", "DeleteFolder", "UpdateFolder", "SyncFolderItems", "Subscribe", "ArchiveItem"] {
            let err = check_read_only(&envelope(&format!(r#"<m:{bad}><m:ItemIds><t:ItemId Id="x"/></m:ItemIds></m:{bad}>"#))).unwrap_err();
            assert!(err.contains(bad), "{err}");
        }
        // Allowed name in a foreign namespace, two operations, a mutating element smuggled in, or garbage.
        assert!(check_read_only(&envelope(r#"<t:GetItem/>"#)).is_err());
        assert!(check_read_only(&envelope(&(get_item_mime_xml(&["a"]) + r#"<m:DeleteItem DeleteType="HardDelete"/>"#))).is_err());
        assert!(check_read_only(&envelope(r#"<m:GetItem><t:ItemChanges><t:SetItemField><t:IsRead>true</t:IsRead></t:SetItemField></t:ItemChanges></m:GetItem>"#)).unwrap_err().contains("ItemChanges"));
        assert!(check_read_only("<not xml").is_err());
        assert!(check_read_only(r#"<x:Envelope xmlns:x="urn:other"><x:Body><m:GetItem xmlns:m="urn:m"/></x:Body></x:Envelope>"#).is_err());
    }

    #[test]
    fn parses_canned_responses_and_errors() {
        let f = parse_get_folder(&get_folder_resp()).unwrap();
        assert_eq!(f[0].as_ref().unwrap(), &FolderInfo { id: "AAMkInbox=".into(), name: "Inbox".into(), total: 42, class: String::new() });
        assert_eq!(f[1].as_ref().unwrap().total, 7);
        let t = utc("2026-12-08T03:00:00Z").unwrap();
        let (items, total) = parse_find_item(&find_item_resp(&[("Message", "A&lt;1", t, 10), ("MeetingRequest", "A2", t, 20)], 5)).unwrap();
        assert_eq!((items[0].id.as_str(), items[0].received, items[1].size, total), ("A<1", Some(t), 20, 5));
        let got = parse_get_item(&resp_doc(&(mime_item("Message", "A1", "Subject: hi\r\n\r\nx") + &err_msg("GetItem", "ErrorItemNotFound")))).unwrap();
        assert_eq!(got[0].as_ref().unwrap().mime.as_deref(), Some(&b"Subject: hi\r\n\r\nx"[..]));
        assert!(got[1].as_ref().unwrap_err().contains("ErrorItemNotFound"));
        let busy = parse(&busy_fault()).unwrap_err();
        assert!(is_throttled(&busy) && busy.contains("29 s"), "{busy}");
        assert!(parse_find_item(&resp_doc(&err_msg("FindItem", "ErrorAccessDenied"))).unwrap_err().contains("ErrorAccessDenied"));
        let folders = resp_doc(&ok_msg("FindFolder", r#"<m:RootFolder TotalItemsInView="3" IncludesLastItemInRange="true"><t:Folders><t:Folder><t:FolderId Id="F1"/><t:DisplayName>项目/归档</t:DisplayName><t:FolderClass>IPF.Note</t:FolderClass></t:Folder><t:CalendarFolder><t:FolderId Id="C1"/><t:DisplayName>Calendar</t:DisplayName></t:CalendarFolder><t:Folder><t:FolderId Id="T1"/><t:DisplayName>Tasks</t:DisplayName><t:FolderClass>IPF.Task</t:FolderClass></t:Folder></t:Folders></m:RootFolder>"#));
        let (list, last) = parse_find_folder(&folders).unwrap();
        assert_eq!((list.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), last), (vec!["项目/归档"], true));
    }

    #[test]
    fn endpoint_derivation_and_validation() {
        assert_eq!(endpoint(&json!({"host": "mail.example.com"})).unwrap(), ("mail.example.com".into(), 443, "mail.example.com".into(), "/EWS/Exchange.asmx".into()));
        assert_eq!(endpoint(&json!({"host": "x", "ews_url": "https://ews.example.com:8443/EWS/Exchange.asmx"})).unwrap(), ("ews.example.com".into(), 8443, "ews.example.com:8443".into(), "/EWS/Exchange.asmx".into()));
        assert!(endpoint(&json!({"ews_url": "http://ews.example.com/EWS/Exchange.asmx"})).unwrap_err().contains("https"));
        assert!(endpoint(&json!({"ews_url": "https://u:p@ews.example.com/EWS/Exchange.asmx"})).unwrap_err().contains("credentials"));
        assert!(endpoint(&json!({})).is_err());
    }

    #[test]
    fn synthesized_mime_normalizes_with_headers_and_full_body() {
        let long_tail = "x".repeat(70_000);
        let it = Item {
            kind: "Message".into(), subject: "季度报告 \"final\"".into(), from: Some(("张三, Ops".into(), "zhang@partner.example.org".into())),
            to: vec![("You".into(), "you@example.com".into())], cc: vec![("Internal Person".into(), String::new())],
            received: utc("2026-12-08T03:00:00Z"), internet_message_id: "<big@partner.example.org>".into(),
            body: format!("Please see the attached deck. {long_tail}\r\n\r\nOn Mon, Someone wrote:\r\n> old\r\n"), ..Default::default()
        };
        let raw = synth_mime(&it);
        let me = vec!["you@example.com".to_string()];
        let r = normalize::normalize(&raw, "k", None, true, &normalize::Ctx { account: "a", folder: "Inbox", folder_is_sent: false, self_addrs: &me }).unwrap();
        let expected_snippet = format!("Please see the attached deck. {long_tail}");
        assert_eq!((r["subject"].as_str(), r["snippet"].as_str(), r["is_direct"].as_bool(), r["partial"].as_bool()), (Some("季度报告 \"final\""), Some(expected_snippet.as_str()), Some(true), Some(true)));
        assert_eq!(r["from"], json!({"name": "张三, Ops", "addr": "zhang@partner.example.org"}));
        assert_eq!(r["message_id_hash"], json!(sha256("big@partner.example.org", 12)));
        assert!(r["date"].as_str().unwrap().starts_with("2026-12-08T"));
    }

    #[test]
    fn exchange_meeting_mime_yields_invites() {
        let me = vec!["you@example.com".to_string()];
        let r = normalize::normalize(meeting_mime(Utc::now()).as_bytes(), "k", None, false, &normalize::Ctx { account: "a", folder: "Inbox", folder_is_sent: false, self_addrs: &me }).unwrap();
        let inv = &r["invites"][0];
        assert_eq!((inv["method"].as_str(), inv["summary"].as_str(), inv["start"].as_str(), inv["end"].as_str(), inv["location"].as_str(), inv["organizer"].as_str()),
            (Some("REQUEST"), Some("项目周会"), Some("2026-12-10T10:00:00"), Some("2026-12-10T11:00:00"), Some("Room 3"), Some("Org Person <org@example.com>")), "{r}");
        assert_eq!(r["snippet"], "请参加本周项目周会。");
    }

    // ---- Local fake EWS server (HTTP/1.1, NTLM on one connection) -------------------------------------------------

    type Script = Arc<dyn Fn(&str, &str) -> (u16, String) + Send + Sync>;
    /// (connection index, event): `t1`, `t3`, `t3-other-conn`, `anon`, or the dispatched operation name.
    type Log = Arc<Mutex<Vec<(usize, String)>>>;

    fn op_name(body: &str) -> String {
        Document::parse(body).ok().and_then(|d| d.descendants().find(|n| n.is_element() && n.tag_name().name() == "Body").and_then(|b| b.children().find(Node::is_element)).map(|n| n.tag_name().name().to_string())).unwrap_or_default()
    }

    fn write_resp(w: &mut TcpStream, status: u16, headers: &str, body: &str, close: bool) {
        let conn = if close { "Connection: close\r\n" } else { "" };
        if body.is_empty() {
            let _ = write!(w, "HTTP/1.1 {status} X\r\n{headers}{conn}Content-Length: 0\r\n\r\n");
        } else {
            // Chunked, like IIS for large SOAP responses.
            let mut out = format!("HTTP/1.1 {status} X\r\nContent-Type: text/xml; charset=utf-8\r\nTransfer-Encoding: chunked\r\n{headers}{conn}\r\n");
            for c in body.as_bytes().chunks(1000) { out.push_str(&format!("{:x}\r\n{}\r\n", c.len(), String::from_utf8_lossy(c))); }
            out.push_str("0\r\n\r\n");
            let _ = w.write_all(out.as_bytes());
        }
    }

    fn serve(idx: usize, stream: TcpStream, script: Script, log: Log, close_after: usize, close_after_t1: bool) {
        let mut r = BufReader::new(stream.try_clone().unwrap());
        let mut w = stream;
        let (mut challenge, mut authed, mut served) = (None::<[u8; 8]>, false, 0usize);
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap_or(0) == 0 { return; }
            let mut headers = vec![];
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 { return; }
                if h == "\r\n" { break; }
                headers.push(h.trim_end().to_string());
            }
            let get = |k: &str| headers.iter().find_map(|h| h.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string()));
            let mut body = vec![0; get("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0)];
            if r.read_exact(&mut body).is_err() { return; }
            let body = String::from_utf8(body).unwrap();
            assert!(line.starts_with("POST /EWS/Exchange.asmx HTTP/1.1"), "{line}");
            match get("Authorization").as_deref().and_then(|a| a.strip_prefix("NTLM ")).map(|t| B64.decode(t).unwrap()) {
                Some(m) if m[8] == 1 => {
                    log.lock().unwrap().push((idx, "t1".into()));
                    let sc = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
                    challenge = Some(sc);
                    let hdr = format!("WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM {}\r\n", B64.encode(ntlm::tests::challenge_message(sc)));
                    write_resp(&mut w, 401, &hdr, "", close_after_t1);
                    if close_after_t1 { return; }
                    continue;
                }
                Some(m) if m[8] == 3 => {
                    let Some(sc) = challenge else {
                        log.lock().unwrap().push((idx, "t3-other-conn".into()));
                        write_resp(&mut w, 401, "", "", false);
                        continue;
                    };
                    log.lock().unwrap().push((idx, "t3".into()));
                    let utf16 = |b: &[u8]| String::from_utf16(&b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap();
                    let (nt, user, domain) = (ntlm::field(&m, 20).unwrap(), utf16(ntlm::field(&m, 36).unwrap()), utf16(ntlm::field(&m, 28).unwrap()));
                    assert_eq!((user.as_str(), domain.as_str()), ("jdoe", "EXAMPLE"));
                    let proof = ntlm::hmac_md5(&ntlm::ntowf_v2(PASSWORD, &user, &domain), &[&sc, &nt[16..]]);
                    if proof[..] != nt[..16] { write_resp(&mut w, 401, "WWW-Authenticate: NTLM\r\n", "", false); continue; }
                    authed = true;
                }
                _ if !authed => {
                    log.lock().unwrap().push((idx, "anon".into()));
                    write_resp(&mut w, 401, "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n", "", false);
                    continue;
                }
                _ => {}
            }
            let op = op_name(&body);
            log.lock().unwrap().push((idx, op.clone()));
            let (status, xml) = script(&op, &body);
            served += 1;
            let close = close_after > 0 && served >= close_after;
            write_resp(&mut w, status, "", &xml, close);
            if close { return; }
        }
    }

    fn spawn(script: Script, close_after: usize, close_after_t1: bool) -> (u16, Log) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let log: Log = Arc::default();
        let lg = log.clone();
        std::thread::spawn(move || {
            let mut idx = 0;
            while let Ok(Some((s, _))) = crate::base::testkit::accept_with_timeout(&l, crate::base::testkit::DEFAULT_ACCEPT_TIMEOUT) {
                let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                let (sc, lg) = (script.clone(), lg.clone());
                std::thread::spawn(move || serve(idx, s, sc, lg, close_after, close_after_t1));
                idx += 1;
            }
        });
        (port, log)
    }

    fn client(port: u16, password: &str) -> http::Client {
        let auth = http::Auth::Ntlm(ntlm::Credentials::parse("EXAMPLE\\jdoe", password));
        http::Client::new(format!("127.0.0.1:{port}"), "/EWS/Exchange.asmx".into(), auth, Box::new(move || {
            let t = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
            t.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            Ok(Box::new(t) as Box<dyn Io>)
        }))
    }

    fn request_ids(body: &str) -> Vec<String> {
        Document::parse(body).unwrap().descendants().filter(|n| n.tag_name().name() == "ItemId").filter_map(|n| n.attribute("Id").map(str::to_string)).collect()
    }

    /// A mailbox with a calendar-carrying meeting request, a meeting request without `text/calendar`, a plain
    /// message and an oversized message (3.5 MB).
    fn mailbox_script(t_new: DateTime<Utc>, t_old: DateTime<Utc>) -> Script {
        Arc::new(move |op: &str, body: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindItem" if body.contains("sentitems") => (200, find_item_resp(&[], 0)),
            "FindItem" if body.contains(&utc_str(t_new)) => (200, find_item_resp(&[("MeetingRequest", "AAMkM1=", t_new, 4000), ("MeetingRequest", "AAMkM2=", t_new, 3000)], 2)),
            "FindItem" => (200, find_item_resp(&[("MeetingRequest", "AAMkM1=", t_new, 4000), ("MeetingRequest", "AAMkM2=", t_new, 3000), ("Message", "AAMkP1=", t_old, 900), ("Message", "AAMkBig=", t_old, 3_500_000)], 4)),
            "GetItem" if body.contains("calendar:Start") => {
                assert_eq!(request_ids(body), ["AAMkM2="]);
                (200, resp_doc(&ok_msg("GetItem", r#"<m:Items><t:MeetingRequest><t:ItemId Id="AAMkM2="/><t:Subject>Budget review</t:Subject><t:Start>2026-12-10T02:00:00Z</t:Start><t:End>2026-12-10T03:00:00Z</t:End><t:Location>Room 2</t:Location><t:Organizer><t:Mailbox><t:Name>Org</t:Name><t:EmailAddress>org@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:Organizer></t:MeetingRequest></m:Items>"#)))
            }
            "GetItem" if body.contains("<t:IncludeMimeContent>false") => {
                assert_eq!(request_ids(body), ["AAMkBig="]);
                (200, resp_doc(&ok_msg("GetItem", &format!(r#"<m:Items><t:Message><t:ItemId Id="AAMkBig="/><t:Subject>大附件</t:Subject><t:DateTimeReceived>{0}</t:DateTimeReceived><t:DateTimeSent>{0}</t:DateTimeSent><t:HasAttachments>true</t:HasAttachments><t:Attachments><t:FileAttachment><t:AttachmentId Id="att"/><t:Name>deck.pptx</t:Name><t:Size>3400000</t:Size></t:FileAttachment></t:Attachments><t:From><t:Mailbox><t:Name>Partner</t:Name><t:EmailAddress>p@partner.example.org</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:From><t:ToRecipients><t:Mailbox><t:Name>You</t:Name><t:EmailAddress>you@example.com</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:ToRecipients><t:InternetMessageId>&lt;big@partner.example.org&gt;</t:InternetMessageId><t:Body BodyType="Text">Deck attached &amp; ready.</t:Body></t:Message></m:Items>"#, utc_str(t_old)))))
            }
            "GetItem" => {
                let ids = request_ids(body);
                assert_eq!(ids, ["AAMkM1=", "AAMkM2=", "AAMkP1="], "MIME batch excludes the oversized item");
                let plain = format!("From: Alice <alice@example.com>\r\nTo: you@example.com\r\nSubject: Status\r\nDate: {}\r\nMessage-ID: <p1@example.com>\r\n\r\nAll green.\r\n", t_old.to_rfc2822());
                let no_cal = format!("From: Org <org@example.com>\r\nTo: you@example.com\r\nSubject: Budget review\r\nDate: {}\r\nMessage-ID: <m2@example.com>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Budget review</p>\r\n", t_new.to_rfc2822());
                (200, resp_doc(&(mime_item("MeetingRequest", "AAMkM1=", &meeting_mime(t_new)) + &mime_item("MeetingRequest", "AAMkM2=", &no_cal) + &mime_item("Message", "AAMkP1=", &plain))))
            }
            other => panic!("unexpected EWS operation {other}"),
        })
    }

    fn col() -> crate::base::sources::Collector {
        crate::base::sources::Collector { domain: "work".into(), kind: "mail".into(), config: json!({"enabled": true, "provider": "ews", "username": "EXAMPLE\\jdoe", "self_aliases": ["you@example.com"], "label": "Exchange"}),
            source_key: "work_mail_ex".into(), inbox: "inbox/work".into(), inbox_key: "work".into(), account: Some("ex".into()), connection: "work-mail".into(), primary: true, label: String::new() }
    }

    #[test]
    fn ntlm_handshake_on_one_connection_then_incremental_sync() {
        let (t_new, t_old) = (Utc::now() - chrono::Duration::hours(1), Utc::now() - chrono::Duration::days(2));
        let t_new = utc(&utc_str(t_new)).unwrap();
        let (port, log) = spawn(mailbox_script(t_new, t_old), 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        assert_eq!((p.inbox.total, p.sent.as_ref().map(|s| s.total)), (42, Some(7)));

        let tmp = util::test_root();
        let out = tmp.path().join("inbox/work/mail/ex");
        let mut seen = json!({});
        let res = super::super::sync_with(&out, &col(), &mut seen, &json!({}), &mut p, None).unwrap();
        assert_eq!((res["status"].as_str(), res["new_count"].as_u64()), (Some("ok"), Some(4)), "{res}");
        let cur = &res["cursor"]["folders"]["inbox"];
        assert_eq!(cur["last_received"], json!(utc_str(t_new)));
        let mut want = vec![item_key("AAMkM1="), item_key("AAMkM2=")];
        want.sort();
        assert_eq!(cur["ids_at_last"], json!(want));

        let doc = util::read_json(&out.join("latest.json"));
        let msgs = doc["messages"].as_array().unwrap();
        let by_subject = |sub: &str| msgs.iter().find(|m| m["subject"] == sub).unwrap_or_else(|| panic!("{sub}: {doc}"));
        assert_eq!(by_subject("项目周会")["invites"][0]["location"], "Room 3");
        let fallback = &by_subject("Budget review")["invites"][0];
        assert_eq!((fallback["summary"].as_str(), fallback["location"].as_str(), fallback["organizer"].as_str(), fallback["method"].as_str()), (Some("Budget review"), Some("Room 2"), Some("Org <org@example.com>"), Some("REQUEST")));
        assert!(fallback["start"].as_str().unwrap().starts_with("2026-12-10T"));
        let big = by_subject("大附件");
        assert_eq!((big["partial"].as_bool(), big["snippet"].as_str(), &big["attachments"]), (Some(true), Some("Deck attached & ready."), &json!([{"name": "deck.pptx", "size": 3400000}])));
        assert_eq!(by_subject("Status")["snippet"], "All green.");

        // NTLM: type 1 and type 3 on the same (only) connection; every request of the run reused it.
        let first_run = log.lock().unwrap().clone();
        assert_eq!(p.connections(), 1);
        assert_eq!(&first_run[..3], &[(0, "t1".to_string()), (0, "t3".into()), (0, "GetFolder".into())]);
        assert!(first_run.iter().all(|(c, e)| *c == 0 && e != "anon" && e != "t3-other-conn"), "{first_run:?}");
        assert!(first_run.iter().filter(|(_, e)| !e.starts_with('t')).all(|(_, e)| READ_OPERATIONS.contains(&e.as_str())));

        // Second run: the boundary items (same timestamp as the cursor) are not fetched again.
        let n_get = |log: &Log| log.lock().unwrap().iter().filter(|(_, e)| e == "GetItem").count();
        let before = n_get(&log);
        let res2 = super::super::sync_with(&out, &col(), &mut seen, &res["cursor"], &mut p, None).unwrap();
        assert_eq!((res2["new_count"].as_u64(), res2["messages_count"].as_u64()), (Some(0), Some(4)), "{res2}");
        assert_eq!(n_get(&log), before, "no GetItem for boundary duplicates");
        assert_eq!(res2["cursor"]["folders"]["inbox"], *cur);
        // `close()` ended the first run's connection; the second run re-authenticated on one new connection.
        let second_run: Vec<_> = log.lock().unwrap()[first_run.len()..].to_vec();
        assert_eq!((p.connections(), &second_run[..2]), (2, &[(1, "t1".to_string()), (1, "t3".into())][..]));
        assert!(second_run.iter().all(|(c, _)| *c == 1));
    }

    #[test]
    fn oversized_items_read_attachments_with_get_attachment_when_enabled() {
        let t0 = Utc::now() - chrono::Duration::hours(2);
        let script: Script = Arc::new(move |op: &str, body: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindItem" => (200, find_item_resp(&[("Message", "AAMkBig=", t0, 5_000_000)], 1)),
            "GetItem" => {
                assert!(body.contains("<t:IncludeMimeContent>false") && body.contains("item:Attachments"));
                (200, resp_doc(&ok_msg("GetItem", &format!(r#"<m:Items><t:Message><t:ItemId Id="AAMkBig="/><t:Subject>附件</t:Subject><t:DateTimeReceived>{0}</t:DateTimeReceived><t:HasAttachments>true</t:HasAttachments><t:Attachments><t:FileAttachment><t:AttachmentId Id="att-1"/><t:Name>deck.pdf</t:Name><t:Size>9</t:Size></t:FileAttachment><t:ItemAttachment><t:AttachmentId Id="att-2"/><t:Name>Fwd</t:Name><t:Size>40</t:Size></t:ItemAttachment><t:FileAttachment><t:AttachmentId Id="att-3"/><t:Name>video.mp4</t:Name><t:Size>30000000</t:Size></t:FileAttachment></t:Attachments><t:Body BodyType="Text">see</t:Body></t:Message></m:Items>"#, utc_str(t0)))))
            }
            "GetAttachment" => {
                let ids: Vec<String> = Document::parse(body).unwrap().descendants().filter(|n| n.tag_name().name() == "AttachmentId").filter_map(|n| n.attribute("Id").map(str::to_string)).collect();
                match ids.as_slice() {
                    [id] if id == "att-1" => (200, resp_doc(&ok_msg("GetAttachment", &format!(r#"<m:Attachments><t:FileAttachment><t:AttachmentId Id="att-1"/><t:Name>deck.pdf</t:Name><t:Content>{}</t:Content></t:FileAttachment></m:Attachments>"#, B64.encode("%PDF-1.4\n"))))),
                    [id] if id == "att-2" => (200, resp_doc(&ok_msg("GetAttachment", &format!(r#"<m:Attachments><t:ItemAttachment><t:AttachmentId Id="att-2"/><t:Message><t:MimeContent CharacterSet="UTF-8">{}</t:MimeContent></t:Message></t:ItemAttachment></m:Attachments>"#, B64.encode("Subject: fwd\r\n\r\nx"))))),
                    [id] if id == "att-3" => (200, resp_doc(&ok_msg("GetAttachment", &format!(r#"<m:Attachments><t:FileAttachment><t:AttachmentId Id="att-3"/><t:Name>video.mp4</t:Name><t:Content>{}</t:Content></t:FileAttachment></m:Attachments>"#, B64.encode("big-video-bytes"))))),
                    other => panic!("unexpected attachment request {other:?}"),
                }
            }
            other => panic!("unexpected EWS operation {other}"),
        });
        let (port, log) = spawn(script, 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        let inbox = Folder { raw: INBOX.into(), name: "Inbox".into(), is_sent: false };
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let b = p.fetch_new(&inbox, &Value::Null, day, 10).unwrap();
        assert!(b.messages[0].attachments.is_empty(), "off by default");
        p.set_attachment_fetch(true);
        let b = p.fetch_new(&inbox, &Value::Null, day, 10).unwrap();
        use crate::data::attachment_store::Part;
        assert_eq!(b.messages[0].attachments, vec![
            Part::fetched("deck.pdf", b"%PDF-1.4\n".to_vec()), Part::fetched("Fwd", b"Subject: fwd\r\n\r\nx".to_vec()), Part::fetched("video.mp4", b"big-video-bytes".to_vec()),
        ]);
        assert!(log.lock().unwrap().iter().filter(|(_, e)| !e.starts_with('t')).all(|(_, e)| READ_OPERATIONS.contains(&e.as_str())));
    }

    #[test]
    fn reconnects_and_reauthenticates_when_the_server_closes_the_connection() {
        let script: Script = Arc::new(|op: &str, _: &str| match op { "GetFolder" => (200, get_folder_resp()), _ => (200, find_item_resp(&[], 0)) });
        let (port, log) = spawn(script, 1, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        let inbox = Folder { raw: INBOX.into(), name: "Inbox".into(), is_sent: false };
        let b = p.fetch_new(&inbox, &Value::Null, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 10).unwrap();
        assert!(b.messages.is_empty() && b.cursor.is_null());
        assert_eq!(p.connections(), 2);
        let log = log.lock().unwrap().clone();
        assert_eq!(log, [(0, "t1".to_string()), (0, "t3".into()), (0, "GetFolder".into()), (1, "t1".into()), (1, "t3".into()), (1, "FindItem".into())]);
    }

    #[test]
    fn wrong_password_and_dropped_handshake_report_auth_errors() {
        let script: Script = Arc::new(|_: &str, _: &str| (200, get_folder_resp()));
        let (port, _) = spawn(script.clone(), 0, false);
        let err = EwsProvider::open(client(port, "wrong"), &json!({})).err().unwrap();
        assert!(err.contains("authentication failed") && !err.contains("wrong"), "{err}");
        let (port, _) = spawn(script, 0, true);
        let err = EwsProvider::open(client(port, PASSWORD), &json!({})).err().unwrap();
        assert!(err.contains("closed the connection during the NTLM handshake"), "{err}");
    }

    #[test]
    fn throttling_stops_the_run_gracefully_and_access_denied_is_a_folder_error() {
        let script: Script = Arc::new(|op: &str, body: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindItem" if body.contains("sentitems") => (200, resp_doc(&err_msg("FindItem", "ErrorAccessDenied"))),
            _ => (500, busy_fault()),
        });
        let (port, log) = spawn(script, 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let sent = Folder { raw: SENT.into(), name: "Sent Items".into(), is_sent: true };
        assert!(p.fetch_new(&sent, &Value::Null, day, 10).err().unwrap().contains("ErrorAccessDenied"));
        let inbox = Folder { raw: INBOX.into(), name: "Inbox".into(), is_sent: false };
        let cursor = json!({"last_received": "2026-12-01T00:00:00Z", "ids_at_last": []});
        let b = p.fetch_new(&inbox, &cursor, day, 10).unwrap();
        assert!(b.messages.is_empty() && b.cursor == cursor && is_throttled(&b.warnings[0]), "{:?}", b.warnings);
        // Later folders in the same run are skipped without contacting the server.
        let n = log.lock().unwrap().len();
        let b = p.fetch_new(&sent, &Value::Null, day, 10).unwrap();
        assert!(b.warnings[0].starts_with("skipped this run") && log.lock().unwrap().len() == n);
        let unknown = Folder { raw: "Archive".into(), name: "Archive".into(), is_sent: false };
        let mut q = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        assert!(q.fetch_new(&unknown, &Value::Null, day, 10).err().unwrap().contains("not found"));
    }

    #[test]
    fn configured_folders_resolve_through_find_folder() {
        let script: Script = Arc::new(|op: &str, _: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindFolder" => (200, resp_doc(&ok_msg("FindFolder", r#"<m:RootFolder TotalItemsInView="2" IncludesLastItemInRange="true"><t:Folders><t:Folder><t:FolderId Id="AAMkProj="/><t:DisplayName>Projects</t:DisplayName><t:FolderClass>IPF.Note</t:FolderClass></t:Folder><t:Folder><t:FolderId Id="AAMkSent="/><t:DisplayName>已发送邮件</t:DisplayName><t:FolderClass>IPF.Note</t:FolderClass></t:Folder></t:Folders></m:RootFolder>"#))),
            _ => (200, find_item_resp(&[], 0)),
        });
        let (port, log) = spawn(script, 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({"folders": ["Projects", "已发送邮件"]})).unwrap();
        let all = p.folders().unwrap();
        let chosen = crate::channels::sync::mail::imap::configured_folders(&all, &["Projects".into(), "已发送邮件".into(), "Inbox".into()]);
        assert_eq!(chosen.iter().map(|f| (f.raw.as_str(), f.is_sent)).collect::<Vec<_>>(), [("AAMkProj=", false), ("AAMkSent=", true), ("inbox", false)]);
        p.fetch_new(&chosen[0], &Value::Null, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 5).unwrap();
        assert!(log.lock().unwrap().iter().any(|(_, e)| e == "FindFolder"));
    }

    #[test]
    fn cursor_boundary_dedupe_and_truncation_without_network() {
        // Pure cursor logic through a provider whose FindItem returns boundary + newer items.
        let t0 = utc("2026-12-08T03:00:00Z").unwrap();
        let t1 = t0 + chrono::Duration::seconds(5);
        let script: Script = Arc::new(move |op: &str, body: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindItem" => {
                assert!(body.contains(r#"MaxEntriesReturned="3""#) && body.contains(&utc_str(t0)), "{body}");
                (200, find_item_resp(&[("Message", "N2", t1, 10), ("Message", "N1", t1, 10), ("Message", "B1", t0, 10)], 5))
            }
            _ => {
                let ids = request_ids(body);
                (200, resp_doc(&ids.iter().map(|id| mime_item("Message", id, &format!("Subject: {id}\r\n\r\nx"))).collect::<String>()))
            }
        });
        let (port, _) = spawn(script, 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        let inbox = Folder { raw: INBOX.into(), name: "Inbox".into(), is_sent: false };
        let cursor = json!({"last_received": utc_str(t0), "ids_at_last": [item_key("B1")]});
        let b = p.fetch_new(&inbox, &cursor, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 2).unwrap();
        assert_eq!(b.messages.iter().map(|m| m.key.clone()).collect::<Vec<_>>(), [item_key("N2"), item_key("N1")]);
        // 5 in view − 3 returned (1 boundary) → 2 older ones not fetched.
        assert_eq!(b.truncated, 2);
        let mut ids = vec![item_key("N1"), item_key("N2")];
        ids.sort();
        assert_eq!(b.cursor, json!({"last_received": utc_str(t1), "ids_at_last": ids}));
    }

    #[test]
    fn on_demand_attachment_refetch_supports_provider_ref_and_legacy_records() {
        let t0 = utc("2026-12-10T03:00:00Z").unwrap();
        let id = normalize::record_id("ex", "Inbox", &item_key("AAMkLegacy="));
        let script: Script = Arc::new(move |op: &str, body: &str| match op {
            "GetFolder" => (200, get_folder_resp()),
            "FindItem" => {
                assert!(body.contains("IsLessThanOrEqualTo"), "uses bounded window: {body}");
                (200, find_item_resp(&[("Message", "AAMkOther=", t0, 100), ("Message", "AAMkLegacy=", t0, 26_000_000)], 2))
            }
            "GetItem" => {
                assert_eq!(request_ids(body), ["AAMkLegacy="]);
                (200, resp_doc(&ok_msg("GetItem", &format!(r#"<m:Items><t:Message><t:ItemId Id="AAMkLegacy="/><t:Subject>V1.3</t:Subject><t:DateTimeReceived>{}</t:DateTimeReceived><t:HasAttachments>true</t:HasAttachments><t:Attachments><t:FileAttachment><t:AttachmentId Id="att-zip"/><t:Name>V1.3.zip</t:Name><t:Size>25165824</t:Size></t:FileAttachment></t:Attachments><t:Body BodyType="Text">see</t:Body></t:Message></m:Items>"#, utc_str(t0)))))
            }
            "GetAttachment" => (200, resp_doc(&ok_msg("GetAttachment", &format!(r#"<m:Attachments><t:FileAttachment><t:AttachmentId Id="att-zip"/><t:Name>V1.3.zip</t:Name><t:Content>{}</t:Content></t:FileAttachment></m:Attachments>"#, B64.encode(b"PK\x03\x04zip"))))),
            other => panic!("unexpected EWS operation {other}"),
        });
        let (port, log) = spawn(script, 0, false);
        let mut p = EwsProvider::open(client(port, PASSWORD), &json!({})).unwrap();
        // 1. Legacy record without `provider_ref`: finds exact ItemId via hash match.
        let legacy = json!({"id": id, "account": "ex", "folder": "Inbox", "date": "2026-12-10T11:00:00+08:00"});
        let parts = p.fetch_message_attachments(&legacy).unwrap();
        assert_eq!(parts, vec![crate::data::attachment_store::Part::fetched("V1.3.zip", b"PK\x03\x04zip".to_vec())]);
        assert!(log.lock().unwrap().iter().any(|(_, e)| e == "FindItem"));

        // 2. Fast path with `provider_ref`: skips FindItem completely.
        let before = log.lock().unwrap().iter().filter(|(_, e)| e == "FindItem").count();
        let fast = json!({"id": id, "account": "ex", "folder": "Inbox", "date": "2026-12-10T11:00:00+08:00", "provider_ref": {"folder_raw": "inbox", "item_id": "AAMkLegacy="}});
        let parts2 = p.fetch_message_attachments(&fast).unwrap();
        assert_eq!(parts2.len(), 1);
        assert_eq!(log.lock().unwrap().iter().filter(|(_, e)| e == "FindItem").count(), before);
        assert!(log.lock().unwrap().iter().filter(|(_, e)| !e.starts_with('t')).all(|(_, e)| READ_OPERATIONS.contains(&e.as_str())));
    }
}
