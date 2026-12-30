//! Minimal, strictly read-only IMAP4rev1 client over rustls.
//!
//! Only the commands needed to read mail are implementable: CAPABILITY, ID, STARTTLS, LOGIN / AUTHENTICATE,
//! LIST, EXAMINE (never SELECT), UID SEARCH, UID FETCH with `BODY.PEEK` / `BODYSTRUCTURE` (never a flag-setting
//! `BODY[]`), NOOP and LOGOUT. [`check_read_only`] rejects anything else before it reaches the socket, so STORE / EXPUNGE / APPEND /
//! COPY / MOVE / SELECT cannot be sent even by mistake. Credentials are never logged or echoed in errors.
use super::{Folder, FolderBatch, MailProvider, RawMessage};
use crate::base::{tls::{Io, tls_stream}, util::Result};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chrono::NaiveDate;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

pub const IO_TIMEOUT: Duration = Duration::from_secs(20);
/// Defensible transport-memory ceiling for a single IMAP literal (~192 MiB decoded base64), guarding against OOM.
const MAX_LITERAL: usize = 256 * 1024 * 1024;
/// Messages above this size are fetched partially (`BODY.PEEK[]<0.N>`): enough for headers, text and invites.
const FULL_FETCH_MAX: u64 = 2 * 1024 * 1024;
const PARTIAL_BYTES: u64 = 512 * 1024;
const FETCH_CHUNK: usize = 20;
/// Fallback Sent folder names when the server does not advertise SPECIAL-USE `\Sent`.
const SENT_FALLBACKS: &[&str] = &["Sent", "Sent Messages", "Sent Items", "[Gmail]/Sent Mail", "已发送", "已发送邮件"];

/// One server response: text with literals elided (`{n}` markers kept) plus the literal payloads in order.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Resp { pub text: String, pub literals: Vec<Vec<u8>> }

/// Verbs this client may ever send. Everything else (SELECT, STORE, EXPUNGE, APPEND, COPY, MOVE, …) is refused.
pub fn check_read_only(cmd: &str) -> Result<()> {
    let upper = cmd.trim_start().to_ascii_uppercase();
    let mut words = upper.split_whitespace();
    let verb = words.next().unwrap_or("");
    let ok = match verb {
        "CAPABILITY" | "ID" | "STARTTLS" | "LOGIN" | "AUTHENTICATE" | "LIST" | "EXAMINE" | "NOOP" | "LOGOUT" => true,
        "UID" => match words.next() {
            Some("SEARCH") => true,
            // Plain BODY[...] sets \Seen; only BODY.PEEK and metadata items are allowed.
            Some("FETCH") => !upper.replace("BODY.PEEK[", "").contains("BODY[") && !upper.contains("RFC822 ") && !upper.contains("RFC822)") && !upper.contains("RFC822.TEXT"),
            _ => false,
        },
        _ => false,
    };
    if ok { Ok(()) } else { Err(format!("refused non-read-only IMAP command: {verb}")) }
}

/// Quotes an IMAP string; CR / LF are rejected (they would end the command line).
pub fn quote(raw: &str) -> Result<String> {
    if raw.contains(['\r', '\n', '\0']) { return Err("IMAP string contains a line break".into()); }
    Ok(format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Decodes an RFC 3501 §5.1.3 modified UTF-7 mailbox name (`&`-shifted base64 of UTF-16BE, `,` for `/`).
pub fn decode_mutf7(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let Some(j) = tail.find('-') else { out.push_str(&rest[i..]); return out };
        let enc = &tail[..j];
        if enc.is_empty() { out.push('&'); } else {
            let mut b64 = enc.replace(',', "/");
            while b64.len() % 4 != 0 { b64.push('='); }
            match B64.decode(b64.as_bytes()) {
                Ok(bytes) if bytes.len() % 2 == 0 => {
                    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                    out.push_str(&String::from_utf16_lossy(&units));
                }
                _ => { out.push('&'); out.push_str(enc); out.push('-'); }
            }
        }
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    out
}

/// Encodes a mailbox name to modified UTF-7.
pub fn encode_mutf7(name: &str) -> String {
    let (mut out, mut pending) = (String::new(), Vec::<u16>::new());
    let flush = |out: &mut String, pending: &mut Vec<u16>| {
        if pending.is_empty() { return; }
        let bytes: Vec<u8> = pending.iter().flat_map(|u| u.to_be_bytes()).collect();
        out.push('&');
        out.push_str(&B64.encode(bytes).trim_end_matches('=').replace('/', ","));
        out.push('-');
        pending.clear();
    };
    for c in name.chars() {
        if (' '..='~').contains(&c) {
            flush(&mut out, &mut pending);
            if c == '&' { out.push_str("&-"); } else { out.push(c); }
        } else {
            let mut buf = [0u16; 2];
            pending.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    flush(&mut out, &mut pending);
    out
}

/// Parses `* CAPABILITY ...` or `[CAPABILITY ...]` into upper-cased atoms.
pub fn parse_capabilities(text: &str) -> Vec<String> {
    let up = text.to_ascii_uppercase();
    let Some(i) = up.find("CAPABILITY ") else { return vec![] };
    up[i + "CAPABILITY ".len()..].split(']').next().unwrap_or("").split_whitespace().map(str::to_string).collect()
}

/// Reads one IMAP astring / quoted string / literal reference starting at `s`; returns (value, rest).
fn read_astring<'a>(s: &'a str, literals: &mut std::slice::Iter<'_, Vec<u8>>) -> Option<(String, &'a str)> {
    let s = s.trim_start();
    if let Some(body) = s.strip_prefix('"') {
        let (mut out, mut esc) = (String::new(), false);
        for (i, c) in body.char_indices() {
            if esc { out.push(c); esc = false; }
            else if c == '\\' { esc = true; }
            else if c == '"' { return Some((out, &body[i + 1..])); }
            else { out.push(c); }
        }
        return None;
    }
    if s.starts_with('{') {
        let end = s.find('}')?;
        let lit = literals.next()?;
        return Some((String::from_utf8_lossy(lit).into_owned(), &s[end + 1..]));
    }
    let end = s.find(|c: char| c.is_whitespace() || c == ')').unwrap_or(s.len());
    (end > 0).then(|| (s[..end].to_string(), &s[end..]))
}

/// Parses one `* LIST (attrs) "delim" name` response into a folder (raw + decoded name, `\Sent` flag).
pub fn parse_list(resp: &Resp) -> Option<Folder> {
    let t = resp.text.strip_prefix("* ")?;
    let rest = t.strip_prefix("LIST ").or_else(|| t.strip_prefix("list "))?;
    let (attrs, rest) = rest.trim_start().strip_prefix('(')?.split_once(')')?;
    let attrs_lc = attrs.to_ascii_lowercase();
    if attrs_lc.split_whitespace().any(|a| a == "\\noselect" || a == "\\nonexistent") { return None; }
    let mut lits = resp.literals.iter();
    let rest = rest.trim_start();
    let rest = if let Some(r) = rest.strip_prefix("NIL") { r } else { read_astring(rest, &mut lits)?.1 };
    let (raw, _) = read_astring(rest, &mut lits)?;
    Some(Folder { name: decode_mutf7(&raw), is_sent: attrs_lc.split_whitespace().any(|a| a == "\\sent"), raw })
}

/// Picks INBOX + the Sent folder (SPECIAL-USE first, then well-known names) from a LIST result.
pub fn default_folders(all: &[Folder], include_sent: bool) -> Vec<Folder> {
    let mut out: Vec<Folder> = all.iter().filter(|f| f.raw.eq_ignore_ascii_case("INBOX")).take(1).cloned().collect();
    if out.is_empty() { out.push(Folder { raw: "INBOX".into(), name: "INBOX".into(), is_sent: false }); }
    if include_sent {
        let sent = all.iter().find(|f| f.is_sent)
            .or_else(|| SENT_FALLBACKS.iter().find_map(|n| all.iter().find(|f| f.name.eq_ignore_ascii_case(n) || f.name.rsplit(['/', '.']).next().is_some_and(|leaf| leaf.eq_ignore_ascii_case(n)))));
        if let Some(f) = sent { out.push(Folder { is_sent: true, ..f.clone() }); }
    }
    out
}

/// Resolves configured folder names (UTF-8 or raw) against the LIST result; unknown names are encoded as-is.
pub fn configured_folders(all: &[Folder], names: &[String]) -> Vec<Folder> {
    names.iter().filter(|n| !n.trim().is_empty()).map(|n| {
        let n = n.trim();
        all.iter().find(|f| f.name == n || f.raw == n || (n.eq_ignore_ascii_case("INBOX") && f.raw.eq_ignore_ascii_case("INBOX"))).cloned()
            .unwrap_or_else(|| Folder { raw: encode_mutf7(n), name: n.into(), is_sent: SENT_FALLBACKS.iter().any(|s| s.eq_ignore_ascii_case(n)) })
    }).collect()
}

fn code_num(text: &str, code: &str) -> Option<u64> {
    let up = text.to_ascii_uppercase();
    let i = up.find(&format!("[{code} "))?;
    up[i + code.len() + 2..].split(']').next()?.trim().parse().ok()
}

/// `(uidvalidity, exists)` from the untagged responses of EXAMINE.
pub fn parse_examine(resps: &[Resp]) -> (Option<u64>, u64) {
    let (mut uv, mut exists) = (None, 0);
    for r in resps {
        if let Some(v) = code_num(&r.text, "UIDVALIDITY") { uv = Some(v); }
        let up = r.text.to_ascii_uppercase();
        if let Some(n) = up.strip_prefix("* ").and_then(|t| t.strip_suffix(" EXISTS")).and_then(|n| n.trim().parse().ok()) { exists = n; }
    }
    (uv, exists)
}

pub fn parse_search(resps: &[Resp]) -> Vec<u32> {
    let mut out: Vec<u32> = resps.iter().filter_map(|r| {
        let up = r.text.to_ascii_uppercase();
        up.strip_prefix("* SEARCH").map(|rest| rest.split_whitespace().filter_map(|n| n.parse().ok()).collect::<Vec<u32>>())
    }).flatten().collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn fetch_item<'a>(up: &'a str, item: &str) -> Option<&'a str> {
    let i = up.find(&format!("{item} "))?;
    Some(up[i + item.len() + 1..].trim_start())
}

/// (uid, RFC822.SIZE, INTERNALDATE, body literal) of one FETCH response.
pub type FetchItem = (u32, Option<u64>, Option<String>, Option<Vec<u8>>);

/// `* n FETCH (UID u RFC822.SIZE s INTERNALDATE "..." BODY[] {n})` → (uid, size, internaldate, body literal).
pub fn parse_fetch(r: &Resp) -> Option<FetchItem> {
    let up = r.text.to_ascii_uppercase();
    if !up.starts_with("* ") || !up.contains(" FETCH ") { return None; }
    let num = |s: &str| s.split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse::<u64>().ok());
    let uid = fetch_item(&up, "UID").and_then(num)? as u32;
    let size = fetch_item(&up, "RFC822.SIZE").and_then(num);
    let idate = up.find("INTERNALDATE \"").map(|i| {
        let start = i + "INTERNALDATE \"".len();
        r.text[start..].split('"').next().unwrap_or("").to_string()
    });
    let body = up.contains("BODY[").then(|| r.literals.last().cloned()).flatten();
    Some((uid, size, idate, body))
}

/// One node of a parsed `BODYSTRUCTURE` (RFC 3501 §7.4.2): `NIL`, a string / atom / number, or a list.
#[derive(Clone, Debug, PartialEq)]
pub enum Sx { Nil, Str(String), List(Vec<Sx>) }
impl Sx {
    fn str(&self) -> Option<&str> { if let Sx::Str(s) = self { Some(s) } else { None } }
    fn list(&self) -> Option<&[Sx]> { if let Sx::List(l) = self { Some(l) } else { None } }
}

/// Parses one parenthesized s-expression starting at `s` (literals `{n}` are taken from `lits` in order).
fn parse_sx<'a>(s: &'a str, lits: &mut std::slice::Iter<'_, Vec<u8>>, depth: usize) -> Option<(Sx, &'a str)> {
    if depth > 40 { return None; }
    let s = s.trim_start();
    if let Some(mut rest) = s.strip_prefix('(') {
        let mut items = vec![];
        loop {
            rest = rest.trim_start();
            if let Some(r) = rest.strip_prefix(')') { return Some((Sx::List(items), r)); }
            if rest.is_empty() { return None; }
            let (item, r) = parse_sx(rest, lits, depth + 1)?;
            items.push(item);
            rest = r;
        }
    }
    if s.len() >= 3 && s[..3].eq_ignore_ascii_case("NIL") && !s[3..].starts_with(|c: char| c.is_ascii_alphanumeric()) { return Some((Sx::Nil, &s[3..])); }
    let (v, rest) = read_astring(s, lits)?;
    Some((Sx::Str(v), rest))
}

/// An attachment part located in a `BODYSTRUCTURE`: section number (`2`, `1.3`), name, encoding and encoded size.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentPart { pub section: String, pub name: String, pub encoding: String, pub size: u64 }

/// RFC 2047 encoded words / RFC 2231 `charset''pct` values in parameter names → text.
fn decode_param(raw: &str, extended: bool) -> String {
    if extended && let Some((charset, rest)) = raw.split_once('\'') {
        let value = rest.split_once('\'').map_or(rest, |(_, v)| v);
        let bytes: Vec<u8> = percent_encoding::percent_decode_str(value).collect();
        if charset.eq_ignore_ascii_case("utf-8") || charset.is_empty() { return String::from_utf8_lossy(&bytes).into_owned(); }
        if let Some(enc) = encoding_rs::Encoding::for_label(charset.as_bytes()) { return enc.decode(&bytes).0.into_owned(); }
        return String::from_utf8_lossy(&bytes).into_owned();
    }
    if raw.contains("=?") {
        let fake = format!("Subject: {raw}\r\n\r\n");
        if let Some(subject) = mail_parser::MessageParser::default().parse_headers(fake.as_bytes()).and_then(|m| m.subject().map(str::to_string)) { return subject; }
    }
    raw.to_string()
}

fn param_name(params: Option<&[Sx]>, keys: &[&str]) -> Option<String> {
    let p = params?;
    let pairs: Vec<(&str, &str)> = p.chunks(2).filter_map(|c| Some((c.first()?.str()?, c.get(1)?.str()?))).collect();
    for k in keys {
        if let Some((_, v)) = pairs.iter().find(|(n, _)| n.eq_ignore_ascii_case(&format!("{k}*"))) { return Some(decode_param(v, true)); }
        // RFC 2231 continuations (`filename*0*`, `filename*1*`, …).
        let parts: Vec<&(&str, &str)> = pairs.iter().filter(|(n, _)| n.to_ascii_lowercase().starts_with(&format!("{k}*")) && n[k.len() + 1..].trim_end_matches('*').parse::<u32>().is_ok()).collect();
        if !parts.is_empty() {
            let joined: String = parts.iter().map(|(_, v)| *v).collect();
            return Some(decode_param(&joined, parts[0].0.ends_with('*')));
        }
        if let Some((_, v)) = pairs.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)) { return Some(decode_param(v, false)); }
    }
    None
}

/// Attachment parts of a `BODYSTRUCTURE`, in order: every non-multipart part except unnamed `text/*` bodies
/// (forwarded `message/rfc822` parts included), mirroring how the normalizer lists attachments.
pub fn attachment_sections(bs: &Sx) -> Vec<AttachmentPart> {
    fn walk(node: &Sx, section: &str, out: &mut Vec<AttachmentPart>) {
        let Some(items) = node.list() else { return };
        if items.first().is_some_and(|f| f.list().is_some()) {
            for (i, child) in items.iter().take_while(|c| c.list().is_some()).enumerate() {
                let sec = if section.is_empty() { (i + 1).to_string() } else { format!("{section}.{}", i + 1) };
                walk(child, &sec, out);
            }
            return;
        }
        let section = if section.is_empty() { "1".to_string() } else { section.to_string() };
        let lc = |i: usize| items.get(i).and_then(Sx::str).unwrap_or("").to_ascii_lowercase();
        let (ty, sub, encoding) = (lc(0), lc(1), lc(5));
        let size = items.get(6).and_then(Sx::str).and_then(|n| n.parse().ok()).unwrap_or(0);
        let rfc822 = ty == "message" && sub == "rfc822";
        let disp_idx = if ty == "text" { 9 } else if rfc822 { 11 } else { 8 };
        let disp = items.get(disp_idx).and_then(Sx::list);
        let disp_kind = disp.and_then(|d| d.first()).and_then(Sx::str).unwrap_or("").to_ascii_lowercase();
        let name = param_name(disp.and_then(|d| d.get(1)).and_then(Sx::list), &["filename"]).or_else(|| param_name(items.get(2).and_then(Sx::list), &["name"]));
        if ty == "text" && name.is_none() && disp_kind != "attachment" { return; }
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| if rfc822 { "forwarded.eml".into() } else { "未命名附件".into() });
        out.push(AttachmentPart { section, name, encoding, size });
    }
    let mut out = vec![];
    walk(bs, "", &mut out);
    out
}

/// `* n FETCH (UID u BODYSTRUCTURE (…))` → (uid, structure).
pub fn parse_bodystructure(r: &Resp) -> Option<(u32, Sx)> {
    let up = r.text.to_ascii_uppercase();
    if !up.starts_with("* ") || !up.contains(" FETCH ") { return None; }
    let uid = fetch_item(&up, "UID")?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    let i = up.find("BODYSTRUCTURE ")? + "BODYSTRUCTURE ".len();
    // Literals before the structure (none in practice) would shift the iterator; count the markers first.
    let skip = r.text[..i].matches('{').count();
    let mut lits = r.literals.iter();
    for _ in 0..skip { lits.next(); }
    parse_sx(&r.text[i..], &mut lits, 0).map(|(sx, _)| (uid, sx))
}

/// Content-Transfer-Encoding decoding of one fetched section (`base64`, `quoted-printable`, else as is).
pub fn decode_section(bytes: &[u8], encoding: &str) -> Option<Vec<u8>> {
    match encoding {
        "base64" => {
            // Decode in 64 KiB stripped chunks to avoid allocating a second full-size copy of `bytes`.
            let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
            let mut chunk = [0u8; 64 * 1024];
            let mut n = 0usize;
            for &b in bytes {
                if b.is_ascii_whitespace() { continue; }
                chunk[n] = b;
                n += 1;
                if n == chunk.len() {
                    B64.decode_vec(&chunk[..n], &mut out).ok()?;
                    n = 0;
                }
            }
            if n > 0 {
                B64.decode_vec(&chunk[..n], &mut out).ok()?;
            }
            Some(out)
        }
        "quoted-printable" => {
            let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
            while i < bytes.len() {
                match bytes[i] {
                    b'=' if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') => i += 3,
                    b'=' if bytes.get(i + 1) == Some(&b'\n') => i += 2,
                    b'=' if i + 2 < bytes.len() && bytes[i + 1].is_ascii_hexdigit() && bytes[i + 2].is_ascii_hexdigit() => {
                        out.push(u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16).ok()?);
                        i += 3;
                    }
                    b => { out.push(b); i += 1; }
                }
            }
            Some(out)
        }
        _ => Some(bytes.to_vec()),
    }
}

/// IMAP `SINCE` date (`7-Dec-2026`).
pub fn imap_date(d: NaiveDate) -> String { d.format("%-d-%b-%Y").to_string() }

/// ID (RFC 2971) parameters: a generic client name only — never personal data.
const CLIENT_ID: &str = "(\"name\" \"Zeno\" \"version\" \"1.0\" \"vendor\" \"Zeno\")";

pub struct Session {
    io: Box<dyn Io>,
    buf: Vec<u8>,
    pos: usize,
    tag: u32,
    pub caps: Vec<String>,
    /// Fetch attachments of oversized messages part by part (attachment collection on).
    pub attachments: bool,
}

impl Session {
    pub fn new(io: Box<dyn Io>) -> Self { Self { io, buf: Vec::with_capacity(8192), pos: 0, tag: 0, caps: vec![], attachments: false } }

    fn fill(&mut self) -> Result<()> {
        if self.pos > 0 && self.pos == self.buf.len() { self.buf.clear(); self.pos = 0; }
        let mut chunk = [0u8; 16 * 1024];
        let n = self.io.read(&mut chunk).map_err(|e| format!("IMAP read failed: {e}"))?;
        if n == 0 { return Err("IMAP connection closed by server".into()); }
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(())
    }

    fn read_line(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(i) = self.buf[self.pos..].windows(2).position(|w| w == b"\r\n") {
                let line = self.buf[self.pos..self.pos + i].to_vec();
                self.pos += i + 2;
                return Ok(line);
            }
            if self.buf.len() - self.pos > 1024 * 1024 { return Err("IMAP response line too long".into()); }
            self.fill()?;
        }
    }

    fn read_exact_n(&mut self, n: usize) -> Result<Vec<u8>> {
        while self.buf.len() - self.pos < n { self.fill()?; }
        let out = self.buf[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(out)
    }

    /// Reads one complete response (following any `{n}` literals).
    pub fn read_resp(&mut self) -> Result<Resp> {
        let mut resp = Resp::default();
        loop {
            let line = String::from_utf8_lossy(&self.read_line()?).into_owned();
            let lit = line.strip_suffix('}').and_then(|l| l.rfind('{').map(|i| &l[i + 1..])).map(|n| n.trim_end_matches('+'))
                .and_then(|n| n.parse::<usize>().ok());
            resp.text.push_str(&line);
            match lit {
                Some(n) if n > MAX_LITERAL => return Err(format!("IMAP literal too large ({n} bytes)")),
                Some(n) => resp.literals.push(self.read_exact_n(n)?),
                None => return Ok(resp),
            }
        }
    }

    fn send_raw(&mut self, line: &str) -> Result<()> {
        self.io.write_all(line.as_bytes()).and_then(|_| self.io.write_all(b"\r\n")).and_then(|_| self.io.flush())
            .map_err(|e| format!("IMAP write failed: {e}"))
    }

    fn next_tag(&mut self) -> String { self.tag += 1; format!("A{}", self.tag) }

    fn finish(&mut self, tag: &str, verb: &str) -> Result<Vec<Resp>> {
        let mut out = vec![];
        loop {
            let r = self.read_resp()?;
            if let Some(rest) = r.text.strip_prefix(tag).and_then(|t| t.strip_prefix(' ')) {
                let (status, msg) = rest.split_once(' ').unwrap_or((rest, ""));
                if status.eq_ignore_ascii_case("OK") {
                    let caps = parse_capabilities(&r.text);
                    if !caps.is_empty() { self.caps = caps; }
                    return Ok(out);
                }
                return Err(format!("IMAP {verb} {}: {}", status.to_ascii_uppercase(), crate::base::util::clip(msg.trim(), 160)));
            }
            if r.text.starts_with("* ") {
                let up = r.text.to_ascii_uppercase();
                let caps = if up.starts_with("* CAPABILITY ") || up.starts_with("* OK [CAPABILITY ") { parse_capabilities(&r.text) } else { vec![] };
                if !caps.is_empty() { self.caps = caps; }
            }
            out.push(r);
        }
    }

    /// Sends one read-only command and collects its untagged responses.
    pub fn command(&mut self, cmd: &str) -> Result<Vec<Resp>> {
        check_read_only(cmd)?;
        let tag = self.next_tag();
        self.send_raw(&format!("{tag} {cmd}"))?;
        let verb = cmd.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
        self.finish(&tag, &verb)
    }

    pub fn greeting(&mut self) -> Result<()> {
        let r = self.read_resp()?;
        let up = r.text.to_ascii_uppercase();
        if up.starts_with("* BYE") { return Err(format!("IMAP server refused connection: {}", crate::base::util::clip(&r.text, 120))); }
        if !up.starts_with("* OK") && !up.starts_with("* PREAUTH") { return Err("unexpected IMAP greeting".into()); }
        self.caps = parse_capabilities(&r.text);
        Ok(())
    }

    pub fn has_cap(&self, cap: &str) -> bool { self.caps.iter().any(|c| c.eq_ignore_ascii_case(cap)) }

    pub fn capability(&mut self) -> Result<()> { self.command("CAPABILITY").map(|_| ()) }

    /// SASL exchange: the initial response is sent only after the server's `+` continuation.
    fn authenticate(&mut self, mech: &str, payload: &str) -> Result<()> {
        let cmd = format!("AUTHENTICATE {mech}");
        check_read_only(&cmd)?;
        let tag = self.next_tag();
        self.send_raw(&format!("{tag} {cmd}"))?;
        let mut sent = false;
        loop {
            let r = self.read_resp()?;
            if r.text.starts_with('+') {
                // A second challenge after the payload is an error report (XOAUTH2); answer empty to get the NO.
                if sent { self.send_raw("")?; } else { self.send_raw(payload)?; sent = true; }
                continue;
            }
            if let Some(rest) = r.text.strip_prefix(&tag).and_then(|t| t.strip_prefix(' ')) {
                let (status, msg) = rest.split_once(' ').unwrap_or((rest, ""));
                if status.eq_ignore_ascii_case("OK") {
                    let caps = parse_capabilities(&r.text);
                    if !caps.is_empty() { self.caps = caps; }
                    return Ok(());
                }
                return Err(format!("IMAP authentication failed: {}", crate::base::util::clip(msg.trim(), 160)));
            }
        }
    }

    /// Logs in with an app password (AUTHENTICATE PLAIN when offered, else LOGIN) or an XOAUTH2 bearer token.
    pub fn login(&mut self, user: &str, secret: &str, auth: &str) -> Result<()> {
        if auth == "xoauth2" {
            let payload = B64.encode(format!("user={user}\x01auth=Bearer {secret}\x01\x01"));
            return self.authenticate("XOAUTH2", &payload);
        }
        if self.has_cap("AUTH=PLAIN") {
            return self.authenticate("PLAIN", &B64.encode(format!("\0{user}\0{secret}")));
        }
        if self.has_cap("LOGINDISABLED") { return Err("IMAP server disables LOGIN on this connection".into()); }
        let cmd = format!("LOGIN {} {}", quote(user)?, quote(secret)?);
        // Hand-rolled to keep the secret out of `command`'s error path.
        let tag = self.next_tag();
        self.send_raw(&format!("{tag} {cmd}"))?;
        self.finish(&tag, "LOGIN").map(|_| ())
    }

    /// RFC 2971 ID with a generic client name (some providers refuse EXAMINE until a client identifies itself).
    pub fn send_id(&mut self) -> Result<()> { self.command(&format!("ID {CLIENT_ID}")).map(|_| ()) }

    pub fn list(&mut self) -> Result<Vec<Folder>> {
        let mut seen = std::collections::HashSet::new();
        Ok(self.command("LIST \"\" \"*\"")?.iter().filter_map(parse_list).filter(|f| seen.insert(f.raw.clone())).collect())
    }

    pub fn examine(&mut self, raw: &str) -> Result<(Option<u64>, u64)> {
        Ok(parse_examine(&self.command(&format!("EXAMINE {}", quote(raw)?))?))
    }

    pub fn uid_search(&mut self, criteria: &str) -> Result<Vec<u32>> {
        Ok(parse_search(&self.command(&format!("UID SEARCH {criteria}"))?))
    }

    /// Fetches metadata, then each body with `BODY.PEEK` (partial for oversized messages). Never sets `\Seen`.
    pub fn fetch(&mut self, uids: &[u32]) -> Result<Vec<RawMessage>> {
        let mut out = vec![];
        for chunk in uids.chunks(FETCH_CHUNK) {
            let set = chunk.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            let meta: Vec<_> = self.command(&format!("UID FETCH {set} (UID RFC822.SIZE INTERNALDATE)"))?.iter().filter_map(parse_fetch).collect();
            let (small, large): (Vec<_>, Vec<_>) = meta.iter().partition(|(_, size, _, _)| size.unwrap_or(0) <= FULL_FETCH_MAX);
            let mut bodies = std::collections::HashMap::new();
            if !small.is_empty() {
                let set = small.iter().map(|m| m.0.to_string()).collect::<Vec<_>>().join(",");
                for (uid, _, _, body) in self.command(&format!("UID FETCH {set} (UID BODY.PEEK[])"))?.iter().filter_map(parse_fetch) {
                    if let Some(b) = body { bodies.insert(uid, (b, false)); }
                }
            }
            for (uid, ..) in &large {
                for (u, _, _, body) in self.command(&format!("UID FETCH {uid} (UID BODY.PEEK[]<0.{PARTIAL_BYTES}>)"))?.iter().filter_map(parse_fetch) {
                    if let Some(b) = body { bodies.insert(u, (b, true)); }
                }
            }
            for (uid, size, idate, _) in meta {
                if let Some((raw, partial)) = bodies.remove(&uid) {
                    let attachments = if partial && self.attachments && !super::normalize::is_bulk_raw(&raw) { self.fetch_attachments(uid)? } else { vec![] };
                    out.push(RawMessage { uid, internal_date: idate, size: size.unwrap_or(raw.len() as u64), raw, partial, key: String::new(), extra: Value::Null, attachments, item_id: None });
                }
            }
        }
        Ok(out)
    }

    /// Attachments of one oversized message: `BODYSTRUCTURE`, then each attachment section with `BODY.PEEK[<n>]`
    /// (never sets `\Seen`), decoded. ≤ 10 per message, without an arbitrary per-file byte cap; the rest is
    /// listed by name and size.
    pub fn fetch_attachments(&mut self, uid: u32) -> Result<Vec<crate::data::attachment_store::Part>> {
        use crate::data::attachment_store::{MAX_PER_MESSAGE, Part, REASON_NOT_FOUND, REASON_OVER_LIMIT};
        let Some((_, bs)) = self.command(&format!("UID FETCH {uid} (UID BODYSTRUCTURE)"))?.iter().filter_map(parse_bodystructure).find(|(u, _)| *u == uid) else { return Ok(vec![]) };
        let mut out = vec![];
        for (i, p) in attachment_sections(&bs).into_iter().take(super::normalize::MAX_ATTACHMENTS).enumerate() {
            let decoded_est = if p.encoding == "base64" { p.size / 4 * 3 } else { p.size };
            if i >= MAX_PER_MESSAGE { out.push(Part::missing(&p.name, decoded_est, REASON_OVER_LIMIT)); continue; }
            if !p.section.bytes().all(|b| b.is_ascii_digit() || b == b'.') { continue; }
            let body = self.command(&format!("UID FETCH {uid} (UID BODY.PEEK[{}])", p.section))?.iter().filter_map(parse_fetch).find(|f| f.0 == uid).and_then(|f| f.3);
            match body.and_then(|b| decode_section(&b, &p.encoding)) {
                Some(bytes) => out.push(Part::fetched(&p.name, bytes)),
                None => out.push(Part::missing(&p.name, decoded_est, REASON_NOT_FOUND)),
            }
        }
        Ok(out)
    }

    pub fn logout(&mut self) { let _ = self.command("LOGOUT"); }
}

fn wrap_tls(host: &str, tcp: TcpStream) -> Result<Box<dyn Io>> { tls_stream(host, tcp, &[]) }

/// TCP connect with the 20 s connect / read / write timeouts.
pub(crate) fn tcp_connect(host: &str, port: u16) -> Result<TcpStream> {
    let addr = (host, port).to_socket_addrs().map_err(|e| format!("cannot resolve {host}: {e}"))?.next()
        .ok_or_else(|| format!("cannot resolve {host}"))?;
    let tcp = TcpStream::connect_timeout(&addr, IO_TIMEOUT).map_err(|e| format!("cannot connect to {host}:{port}: {e}"))?;
    tcp.set_read_timeout(Some(IO_TIMEOUT)).and_then(|_| tcp.set_write_timeout(Some(IO_TIMEOUT))).map_err(|e| e.to_string())?;
    Ok(tcp)
}

/// Opens an authenticated session: TCP (20s connect/read/write timeouts) → implicit TLS or STARTTLS → ID (if
/// advertised) → login → ID again when only advertised post-login.
pub fn connect(cfg: &Value, secret: &str) -> Result<Session> {
    let host = crate::base::util::s(&cfg["host"]).trim().to_string();
    if host.is_empty() { return Err("mail account missing `host`".into()); }
    let tls_mode = Some(crate::base::util::s(&cfg["tls"])).filter(|t| !t.is_empty()).unwrap_or_else(|| "implicit".into());
    let port = cfg["port"].as_u64().filter(|p| (1..=65535).contains(p)).unwrap_or(if tls_mode == "starttls" { 143 } else { 993 }) as u16;
    let tcp = tcp_connect(&host, port)?;
    let mut sess = if tls_mode == "starttls" {
        let mut plain = Session::new(Box::new(tcp.try_clone().map_err(|e| e.to_string())?));
        plain.greeting()?;
        if plain.caps.is_empty() { plain.capability()?; }
        if !plain.has_cap("STARTTLS") { return Err("IMAP server does not offer STARTTLS; refusing to log in over plaintext".into()); }
        plain.command("STARTTLS")?;
        if plain.pos != plain.buf.len() { return Err("unexpected data after STARTTLS".into()); }
        let mut s = Session::new(wrap_tls(&host, tcp)?);
        s.tag = plain.tag;
        s.capability()?;
        s
    } else {
        let mut s = Session::new(wrap_tls(&host, tcp)?);
        s.greeting()?;
        s
    };
    open_session(&mut sess, cfg, secret)?;
    Ok(sess)
}

/// Post-TLS handshake shared with tests: capabilities, ID, login.
pub fn open_session(sess: &mut Session, cfg: &Value, secret: &str) -> Result<()> {
    if sess.caps.is_empty() { sess.capability()?; }
    let mut id_sent = false;
    if sess.has_cap("ID") { sess.send_id()?; id_sent = true; }
    let user = crate::base::util::s(&cfg["username"]);
    let auth = Some(crate::base::util::s(&cfg["auth"])).filter(|a| !a.is_empty()).unwrap_or_else(|| "password".into());
    sess.login(user.trim(), secret, &auth)?;
    if !sess.has_cap("IMAP4REV1") && !sess.has_cap("IMAP4REV2") { sess.capability()?; }
    if !id_sent && sess.has_cap("ID") { sess.send_id()?; }
    Ok(())
}

/// IMAP implementation of [`MailProvider`].
pub struct ImapProvider { pub sess: Session }

impl MailProvider for ImapProvider {
    fn folders(&mut self) -> Result<Vec<Folder>> { self.sess.list() }

    fn fetch_new(&mut self, folder: &Folder, cursor: &Value, since: NaiveDate, max: usize) -> Result<FolderBatch> {
        let (uv, exists) = self.sess.examine(&folder.raw)?;
        let uidvalidity = uv.ok_or_else(|| format!("{}: server sent no UIDVALIDITY", folder.name))?;
        let prev_uv = cursor["uidvalidity"].as_u64();
        let last_uid = cursor["last_uid"].as_u64().map(|n| n as u32).filter(|_| prev_uv == Some(uidvalidity));
        let reset = prev_uv.is_some_and(|p| p != uidvalidity);
        let mut uids = if exists == 0 { vec![] } else {
            match last_uid {
                Some(last) => self.sess.uid_search(&format!("UID {}:*", last.saturating_add(1)))?.into_iter().filter(|u| *u > last).collect(),
                None => self.sess.uid_search(&format!("SINCE {}", imap_date(since)))?,
            }
        };
        let newest = uids.last().copied().or(last_uid).unwrap_or(0);
        let truncated = uids.len().saturating_sub(max);
        if truncated > 0 { uids.drain(..truncated); }
        let mut messages = self.sess.fetch(&uids)?;
        for m in &mut messages { m.key = format!("{uidvalidity}:{}", m.uid); }
        Ok(FolderBatch { messages, cursor: json!({"uidvalidity": uidvalidity, "last_uid": newest}), truncated, reset, warnings: vec![] })
    }

    fn close(&mut self) { self.sess.logout(); }

    fn set_attachment_fetch(&mut self, on: bool) { self.sess.attachments = on; }

    fn fetch_message_attachments(&mut self, rec: &Value) -> Result<Vec<crate::data::attachment_store::Part>> {
        use crate::base::util::s;
        let sid = s(&rec["id"]).trim().to_string();
        let account = s(&rec["account"]).trim().to_string();
        let folder_name = s(&rec["folder"]).trim().to_string();
        if sid.is_empty() || folder_name.is_empty() {
            return Err("邮件记录缺少 id 或 folder，无法定位服务器邮件".into());
        }
        let pref = &rec["provider_ref"];
        let mut folder_raw = s(&pref["folder_raw"]).trim().to_string();
        if folder_raw.is_empty() {
            if let Ok(all) = self.sess.list()
                && let Some(found) = all.iter().find(|f| {
                    f.name == folder_name
                        || f.raw == folder_name
                        || (folder_name.eq_ignore_ascii_case("INBOX") && f.raw.eq_ignore_ascii_case("INBOX"))
                })
            {
                folder_raw = found.raw.clone();
            } else {
                folder_raw = encode_mutf7(&folder_name);
            }
        }
        let (uv, exists) = self.sess.examine(&folder_raw)?;
        let uidvalidity = uv.ok_or_else(|| format!("{folder_name}: server sent no UIDVALIDITY"))?;
        if exists == 0 {
            return Err("邮箱文件夹为空，未找到该邮件".into());
        }
        let mut uid: Option<u32> = s(&pref["key"]).trim().split_once(':').and_then(|(uv_s, u_s)| {
            (uv_s.parse::<u64>().ok() == Some(uidvalidity)).then(|| u_s.parse::<u32>().ok()).flatten()
        });
        if uid.is_none() {
            let parsed_day = chrono::DateTime::parse_from_rfc3339(s(&rec["date"]).trim())
                .ok()
                .map(|d| d.date_naive());
            let mut windows: Vec<String> = vec![];
            if let Some(day) = parsed_day {
                windows.push(format!(
                    "SINCE {} BEFORE {}",
                    imap_date(day - chrono::Duration::days(2)),
                    imap_date(day + chrono::Duration::days(2)),
                ));
                windows.push(format!("SINCE {}", imap_date(day - chrono::Duration::days(14))));
            } else {
                let since = chrono::Local::now().date_naive() - chrono::Duration::days(31);
                windows.push(format!("SINCE {}", imap_date(since)));
            }
            for criteria in windows {
                let uids = self.sess.uid_search(&criteria)?;
                if let Some(found) = uids.into_iter().find(|u| {
                    super::normalize::record_id(&account, &folder_name, &format!("{uidvalidity}:{u}")) == sid
                }) {
                    uid = Some(found);
                    break;
                }
            }
        }
        let uid = uid.ok_or_else(|| "IMAP 服务器上未找到该邮件（可能已被移动或删除）".to_string())?;
        self.sess.fetch_attachments(uid)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    /// In-memory server transcript: reads come from `input`, writes are captured for assertions.
    pub struct Script { input: Cursor<Vec<u8>>, pub written: std::sync::Arc<std::sync::Mutex<Vec<u8>>> }
    impl Read for Script { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { self.input.read(b) } }
    impl Write for Script {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.written.lock().unwrap().extend_from_slice(b); Ok(b.len()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    pub fn scripted(server: &[u8]) -> (Session, std::sync::Arc<std::sync::Mutex<Vec<u8>>>) {
        let written = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        (Session::new(Box::new(Script { input: Cursor::new(server.to_vec()), written: written.clone() })), written)
    }

    #[test]
    fn read_only_guard_refuses_mutating_commands() {
        for ok in ["CAPABILITY", "EXAMINE \"INBOX\"", "UID SEARCH SINCE 1-Dec-2026", "UID FETCH 1,2 (UID BODY.PEEK[])", "UID FETCH 3 (UID BODY.PEEK[]<0.100>)", "UID FETCH 3 (UID BODYSTRUCTURE)", "UID FETCH 3 (UID BODY.PEEK[2.1])", "LIST \"\" \"*\"", "LOGOUT"] {
            assert!(check_read_only(ok).is_ok(), "{ok}");
        }
        for bad in ["SELECT INBOX", "STORE 1 +FLAGS (\\Seen)", "UID STORE 1 +FLAGS (\\Deleted)", "EXPUNGE", "UID EXPUNGE 1", "APPEND INBOX {3}", "COPY 1 Trash", "UID COPY 1 Trash", "UID MOVE 1 Trash", "MOVE 1 x", "UID FETCH 1 (BODY[])", "UID FETCH 1 (BODY[2])", "UID FETCH 1 (RFC822)", "UID FETCH 1 BODY[TEXT]", "DELETE INBOX", "CREATE x", "RENAME a b", "SUBSCRIBE x"] {
            assert!(check_read_only(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn modified_utf7_round_trips() {
        assert_eq!(decode_mutf7("&XfJT0ZAB-"), "已发送");
        assert_eq!(decode_mutf7("INBOX"), "INBOX");
        assert_eq!(decode_mutf7("A&-B"), "A&B");
        assert_eq!(decode_mutf7("~peter/mail/&U,BTFw-/&ZeVnLIqe-"), "~peter/mail/台北/日本語");
        for s in ["已发送", "Sent Messages", "A&B", "台北/日本語", "草稿箱"] { assert_eq!(decode_mutf7(&encode_mutf7(s)), s); }
        assert_eq!(encode_mutf7("已发送"), "&XfJT0ZAB-");
    }

    #[test]
    fn list_examine_search_and_fetch_parse_canned_responses() {
        let r = |t: &str| Resp { text: t.into(), literals: vec![] };
        let folders: Vec<_> = [
            r("* LIST (\\HasNoChildren) \"/\" \"INBOX\""), r("* LIST (\\HasNoChildren \\Sent) \"/\" \"&XfJT0ZAB-\""),
            r("* LIST (\\Noselect \\HasChildren) \"/\" \"[Gmail]\""), r("* LIST (\\HasNoChildren) \"/\" Drafts"),
            Resp { text: "* LIST () \".\" {12}".into(), literals: vec![b"Sent Message".to_vec()] },
        ].iter().filter_map(parse_list).collect();
        assert_eq!(folders.iter().map(|f| (f.name.as_str(), f.is_sent)).collect::<Vec<_>>(), [("INBOX", false), ("已发送", true), ("Drafts", false), ("Sent Message", false)]);
        let d = default_folders(&folders, true);
        assert_eq!(d.iter().map(|f| f.raw.as_str()).collect::<Vec<_>>(), ["INBOX", "&XfJT0ZAB-"]);
        assert_eq!(default_folders(&folders, false).len(), 1);
        let fallback = vec![Folder { raw: "INBOX.Sent".into(), name: "INBOX.Sent".into(), is_sent: false }];
        assert_eq!(default_folders(&fallback, true)[1].raw, "INBOX.Sent");
        assert_eq!(configured_folders(&folders, &["已发送".into(), "Archive/归档".into()]).iter().map(|f| f.raw.as_str()).collect::<Vec<_>>(), ["&XfJT0ZAB-", "Archive/&X1JoYw-"]);
        assert_eq!(parse_examine(&[r("* 172 EXISTS"), r("* OK [UIDVALIDITY 3857529045] UIDs valid"), r("* OK [UIDNEXT 4392] Predicted next UID")]), (Some(3857529045), 172));
        assert_eq!(parse_search(&[r("* SEARCH 9 2 5"), r("* SEARCH")]), vec![2, 5, 9]);
        let f = Resp { text: "* 12 FETCH (UID 345 RFC822.SIZE 20 INTERNALDATE \"07-Dec-2026 10:00:00 +0800\" BODY[] {5})".into(), literals: vec![b"hello".to_vec()] };
        assert_eq!(parse_fetch(&f), Some((345, Some(20), Some("07-Dec-2026 10:00:00 +0800".into()), Some(b"hello".to_vec()))));
        assert_eq!(imap_date(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()), "7-Dec-2026");
    }

    #[test]
    fn session_handles_literals_auth_and_never_selects() {
        let server = b"* OK [CAPABILITY IMAP4rev1 ID AUTH=PLAIN] ready\r\n\
            * ID (\"name\" \"srv\")\r\nA1 OK ID done\r\n\
            + \r\nA2 OK [CAPABILITY IMAP4rev1 ID] logged in\r\n\
            * LIST (\\HasNoChildren) \"/\" INBOX\r\n* LIST (\\Sent) \"/\" {4}\r\nSent\r\nA3 OK list\r\n\
            * 2 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\nA4 OK [READ-ONLY] examined\r\n\
            * SEARCH 10 11\r\nA5 OK search\r\n\
            * 1 FETCH (UID 10 RFC822.SIZE 9 INTERNALDATE \"07-Dec-2026 10:00:00 +0800\")\r\n* 2 FETCH (UID 11 RFC822.SIZE 9 INTERNALDATE \"07-Dec-2026 11:00:00 +0800\")\r\nA6 OK fetch\r\n\
            * 1 FETCH (UID 10 BODY[] {9}\r\nSubject:a)\r\n* 2 FETCH (UID 11 BODY[] {9}\r\nSubject:b)\r\nA7 OK fetch\r\n\
            * BYE\r\nA8 OK bye\r\n";
        let (mut sess, written) = scripted(server);
        sess.greeting().unwrap();
        open_session(&mut sess, &json!({"username": "you@example.com", "auth": "password"}), "app-pass").unwrap();
        let mut p = ImapProvider { sess };
        let folders = p.folders().unwrap();
        assert_eq!(folders.iter().map(|f| (f.raw.as_str(), f.is_sent)).collect::<Vec<_>>(), [("INBOX", false), ("Sent", true)]);
        let batch = p.fetch_new(&folders[0], &Value::Null, NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 100).unwrap();
        assert_eq!(batch.messages.iter().map(|m| (m.key.as_str(), m.raw.as_slice())).collect::<Vec<_>>(), [("7:10", &b"Subject:a"[..]), ("7:11", &b"Subject:b"[..])]);
        assert_eq!(batch.cursor, json!({"uidvalidity": 7, "last_uid": 11}));
        p.close();
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(sent.contains("A1 ID (\"name\" \"Zeno\"") && sent.contains("A2 AUTHENTICATE PLAIN\r\n") && sent.contains("A4 EXAMINE \"INBOX\"") && sent.contains("A5 UID SEARCH SINCE 1-Dec-2026"));
        assert!(sent.contains("A7 UID FETCH 10,11 (UID BODY.PEEK[])") && !sent.contains("SELECT") && !sent.contains("STORE"));
        // The SASL payload carries the secret base64-encoded; it must not appear in plain text anywhere.
        assert!(!sent.contains("app-pass"));
    }

    #[test]
    fn bodystructure_locates_attachments_and_oversized_messages_fetch_parts_read_only() {
        let r = |t: &str, lits: Vec<Vec<u8>>| Resp { text: t.into(), literals: lits };
        let bs = r("* 3 FETCH (UID 42 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"utf-8\") NIL NIL \"7BIT\" 12 1 NIL NIL NIL) (\"APPLICATION\" \"PDF\" (\"NAME\" \"plan.pdf\") NIL NIL \"BASE64\" 16 NIL (\"attachment\" (\"FILENAME\" \"plan.pdf\")) NIL) (\"APPLICATION\" \"OCTET-STREAM\" NIL NIL NIL \"BASE64\" 8 NIL (\"attachment\" (\"FILENAME*\" \"utf-8''%E6%8A%A5%E4%BB%B7.xlsx\")) NIL) (\"TEXT\" \"PLAIN\" NIL NIL NIL \"QUOTED-PRINTABLE\" 10 1 NIL (\"attachment\" (\"filename\" {9})) NIL) \"MIXED\" (\"BOUNDARY\" \"b\") NIL NIL))", vec![b"notes.txt".to_vec()]);
        let (uid, sx) = parse_bodystructure(&bs).unwrap();
        let parts = attachment_sections(&sx);
        assert_eq!(uid, 42);
        assert_eq!(parts.iter().map(|p| (p.section.as_str(), p.name.as_str(), p.encoding.as_str())).collect::<Vec<_>>(),
            [("2", "plan.pdf", "base64"), ("3", "报价.xlsx", "base64"), ("4", "notes.txt", "quoted-printable")]);
        assert_eq!(decode_section(b"a=3Db=\r\nc", "quoted-printable").unwrap(), b"a=bc");
        assert_eq!(decode_param("=?UTF-8?B?5oql5Lu3LnBkZg==?=", false), "报价.pdf");

        // Oversized message: partial body, then BODYSTRUCTURE + BODY.PEEK[<section>] per attachment (including >20 MB).
        let server = b"* 1 FETCH (UID 9 RFC822.SIZE 3000000 INTERNALDATE \"07-Dec-2026 10:00:00 +0800\")\r\nA1 OK fetch\r\n\
            * 1 FETCH (UID 9 BODY[]<0> {20}\r\nSubject: big\r\n\r\nbody)\r\nA2 OK fetch\r\n\
            * 1 FETCH (UID 9 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1 NIL NIL NIL) (\"APPLICATION\" \"PDF\" (\"NAME\" \"deck.pdf\") NIL NIL \"BASE64\" 12 NIL (\"attachment\" NIL) NIL) (\"VIDEO\" \"MP4\" (\"NAME\" \"huge.mp4\") NIL NIL \"BASE64\" 40000000 NIL NIL NIL) \"MIXED\" NIL NIL NIL))\r\nA3 OK fetch\r\n\
            * 1 FETCH (UID 9 BODY[2] {12}\r\nJVBERi0xLjQK)\r\nA4 OK fetch\r\n\
            * 1 FETCH (UID 9 BODY[3] {8}\r\nbXA0ZGF0)\r\nA5 OK fetch\r\n";
        let (mut sess, written) = scripted(server);
        sess.attachments = true;
        let msgs = sess.fetch(&[9]).unwrap();
        assert!(msgs[0].partial);
        assert_eq!(msgs[0].attachments, vec![
            crate::data::attachment_store::Part::fetched("deck.pdf", b"%PDF-1.4\n".to_vec()),
            crate::data::attachment_store::Part::fetched("huge.mp4", b"mp4dat".to_vec()),
        ]);
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(sent.contains("A3 UID FETCH 9 (UID BODYSTRUCTURE)") && sent.contains("A4 UID FETCH 9 (UID BODY.PEEK[2])") && sent.contains("A5 UID FETCH 9 (UID BODY.PEEK[3])"), "{sent}");
        assert!(!sent.contains("BODY[2]") || sent.contains("BODY.PEEK[2]"));
        for line in sent.lines() { assert!(check_read_only(line.split_once(' ').map_or("", |(_, c)| c)).is_ok(), "{line}"); }
    }

    #[test]
    fn incremental_fetch_uses_last_uid_and_detects_uidvalidity_reset() {
        let server = b"* 3 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\nA1 OK examined\r\n* SEARCH 11\r\nA2 OK search\r\n\
            * 3 EXISTS\r\n* OK [UIDVALIDITY 8] ok\r\nA3 OK examined\r\n* SEARCH\r\nA4 OK search\r\n";
        let (sess, written) = scripted(server);
        let mut p = ImapProvider { sess };
        let inbox = Folder { raw: "INBOX".into(), name: "INBOX".into(), is_sent: false };
        let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let b = p.fetch_new(&inbox, &json!({"uidvalidity": 7, "last_uid": 11}), day, 100).unwrap();
        assert!(b.messages.is_empty() && !b.reset && b.cursor["last_uid"] == 11);
        let b = p.fetch_new(&inbox, &json!({"uidvalidity": 7, "last_uid": 11}), day, 100).unwrap();
        assert!(b.reset && b.cursor == json!({"uidvalidity": 8, "last_uid": 0}));
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(sent.contains("A2 UID SEARCH UID 12:*") && sent.contains("A4 UID SEARCH SINCE 1-Dec-2026"), "{sent}");
    }

    #[test]
    fn on_demand_attachment_refetch_supports_provider_ref_and_legacy_records() {
        let id = super::super::normalize::record_id("main", "INBOX", "7:9");
        // 1. Fast path with `provider_ref`.
        let fast_srv = b"* 5 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\nA1 OK examined\r\n\
            * 1 FETCH (UID 9 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1 NIL NIL NIL) (\"APPLICATION\" \"ZIP\" (\"NAME\" \"V1.3.zip\") NIL NIL \"BASE64\" 12 NIL (\"attachment\" NIL) NIL) \"MIXED\" NIL NIL NIL))\r\nA2 OK bs\r\n\
            * 1 FETCH (UID 9 BODY[2] {8}\r\nUEsDBAoA)\r\nA3 OK part\r\n";
        let (sess, written) = scripted(fast_srv);
        let mut p = ImapProvider { sess };
        let rec = json!({"id": id, "account": "main", "folder": "INBOX", "date": "2026-12-10T10:00:00+08:00", "provider_ref": {"folder_raw": "INBOX", "key": "7:9"}});
        let parts = p.fetch_message_attachments(&rec).unwrap();
        assert_eq!(parts, vec![crate::data::attachment_store::Part::fetched("V1.3.zip", b"PK\x03\x04\n\x00".to_vec())]);
        let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(!sent.contains("UID SEARCH"), "fast path skips search: {sent}");

        // 2. Legacy record without `provider_ref`: LIST -> EXAMINE -> UID SEARCH window -> exact record_id hash match.
        let legacy_srv = b"* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\nA1 OK list\r\n\
            * 5 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\nA2 OK examined\r\n\
            * SEARCH 8 9 10\r\nA3 OK search\r\n\
            * 1 FETCH (UID 9 BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1 NIL NIL NIL) (\"APPLICATION\" \"PDF\" (\"NAME\" \"deck.pdf\") NIL NIL \"BASE64\" 12 NIL (\"attachment\" NIL) NIL) \"MIXED\" NIL NIL NIL))\r\nA4 OK bs\r\n\
            * 1 FETCH (UID 9 BODY[2] {12}\r\nJVBERi0xLjQK)\r\nA5 OK part\r\n";
        let (sess2, written2) = scripted(legacy_srv);
        let mut p2 = ImapProvider { sess: sess2 };
        let legacy_rec = json!({"id": id, "account": "main", "folder": "INBOX", "date": "2026-12-10T10:00:00+08:00"});
        let parts2 = p2.fetch_message_attachments(&legacy_rec).unwrap();
        assert_eq!(parts2, vec![crate::data::attachment_store::Part::fetched("deck.pdf", b"%PDF-1.4\n".to_vec())]);
        let sent2 = String::from_utf8(written2.lock().unwrap().clone()).unwrap();
        assert!(sent2.contains("UID SEARCH SINCE 8-Dec-2026 BEFORE 12-Dec-2026") && sent2.contains("BODY.PEEK[2]"), "{sent2}");
    }

    #[test]
    fn login_falls_back_to_quoted_login_and_reports_no_without_secret() {
        let (mut sess, written) = scripted(b"* OK [CAPABILITY IMAP4rev1] hi\r\nA1 NO [AUTHENTICATIONFAILED] Invalid credentials\r\n");
        sess.greeting().unwrap();
        let err = sess.login("you@example.com", "pa\"ss", "password").unwrap_err();
        assert!(err.contains("AUTHENTICATIONFAILED") && !err.contains("pa\"ss"), "{err}");
        assert!(String::from_utf8(written.lock().unwrap().clone()).unwrap().starts_with("A1 LOGIN \"you@example.com\" \"pa\\\"ss\""));
        assert!(quote("a\r\nb").is_err());
    }
}
