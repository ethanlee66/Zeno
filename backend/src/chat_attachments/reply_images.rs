//! Local pictures a reply refers to (`![…](/path/a.png)` or `[a.png](file:///…)`). They are copied into the session's
//! attachments when the reply is stored: the console and the phone then load them by id, no route takes a path, and a
//! screenshot that is deleted or overwritten later stays what the reply showed.
use super::{lookup, meta_path, session_dir, store_image, touch};
use crate::{events, local_path, platform, session_store::images as stored, util::{self, sniff_mime}};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io::Read as _, path::Path};

const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_PER_REPLY: usize = 24;
const EXTS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// A markdown link to a local address; which of them are shown as pictures is up to the client.
const LOCAL_LINK: &str = r"\[[^\]\n]*\]\((<[^>\n]+>|(?:file://|/|~/|[A-Za-z]:[\\/])(?:[^()\n]|\([^()\n]*\))+)\)";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplyImage {
    /// The link target as written, without `<>`.
    pub src: String,
    /// The attachment; null when the original was already gone.
    pub id: Option<String>,
}

enum Found { Image(&'static str, Vec<u8>), Gone, Other }

/// Copies the local pictures `text` refers to into the session's attachments. What is no picture (by its content) or is
/// too large is left out, so its link stays a link.
pub fn capture(root: &Path, session_id: &str, text: &str) -> Vec<ReplyImage> {
    if !crate::chat::valid_session_id(session_id) { return vec![]; }
    let (mut seen, mut out) = (HashSet::new(), vec![]);
    for link in util::rx(LOCAL_LINK).captures_iter(text).flatten() {
        let src = link[1].trim_start_matches('<').trim_end_matches('>').trim();
        if !has_image_ext(src) || !seen.insert(src.to_string()) { continue; }
        if out.len() == MAX_PER_REPLY { break; }
        let id = match read_image(src) {
            Found::Image(mime, bytes) => match keep(root, session_id, src, mime, &bytes) {
                Ok(id) => Some(id),
                Err(e) => { events::log_error(root, &format!("picture of a reply not stored: {e}")); continue; }
            },
            Found::Gone => None,
            Found::Other => continue,
        };
        out.push(ReplyImage { src: src.into(), id });
    }
    out
}

/// Replies stored before pictures were kept with them.
pub fn backfill(root: &Path) {
    let rows = match stored::pending(root) {
        Ok(rows) => rows,
        Err(e) => return events::log_error(root, &format!("pictures of old replies not read: {e}")),
    };
    for row in rows {
        if let Err(e) = stored::set(root, &row, &capture(root, &row.session, &row.text)) {
            return events::log_error(root, &format!("pictures of old replies not stored: {e}"));
        }
    }
}

fn has_image_ext(src: &str) -> bool {
    src.rsplit_once('.').is_some_and(|(_, e)| EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn read_image(src: &str) -> Found {
    // Two separators name another computer: asking for its file would send it this user's Windows credentials.
    let is_share = |p: &str| p.starts_with(['/', '\\']) && p[1..].starts_with(['/', '\\']);
    if local_path::decode(src).map_or(true, |p| is_share(&p)) { return Found::Other; }
    let path = match local_path::resolve(src) {
        Ok(path) => path,
        Err((404, _)) => return Found::Gone,
        Err(_) => return Found::Other,
    };
    // Checked before it is opened: opening a pipe would wait for its writer.
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES) { return Found::Other; }
    let mut bytes = vec![];
    let read = platform::open_regular_nofollow(&path).and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut bytes));
    match sniff_mime(&bytes) {
        Some(mime) if read.is_ok() && bytes.len() as u64 <= MAX_BYTES => Found::Image(mime, bytes),
        _ => Found::Other,
    }
}

fn keep(root: &Path, session_id: &str, src: &str, mime: &str, bytes: &[u8]) -> util::Result<String> {
    let dir = session_dir(root, session_id);
    let id = format!("{}.{}", util::sha256(bytes, 16), super::ext_of(mime));
    // The owner may have sent this very picture: it keeps the name it has.
    if lookup(root, session_id, &id).is_some() && meta_path(&dir, &id).is_file() {
        touch(&dir.join(&id));
        return Ok(id);
    }
    let name = local_path::decode(src).unwrap_or_default();
    Ok(store_image(&dir, &name, mime, bytes)?.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chat_attachments::{lookup, serve}, session_store};
    use serde_json::json;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";
    const JPG: &[u8] = b"\xFF\xD8\xFF\xE0 jpg";

    #[test]
    fn a_reply_keeps_the_pictures_it_refers_to() {
        let (root, shots) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (r, dir) = (root.path(), shots.path().to_string_lossy().replace('\\', "/"));
        fs::write(shots.path().join("a.png"), PNG).unwrap();
        fs::write(shots.path().join("b (1) 图.JPG"), JPG).unwrap();
        fs::write(shots.path().join("secret.png"), "not a picture").unwrap();
        fs::write(shots.path().join("notes.txt"), PNG).unwrap();
        fs::create_dir(shots.path().join("folder.png")).unwrap();
        let text = format!(
            "![To-do]({dir}/a.png)\n- 截图：[a.png]({dir}/a.png) and [b](<{dir}/b (1) 图.JPG>)\n[old.png]({dir}/old.png)\n\
             [x]({dir}/secret.png) [y]({dir}/notes.txt) [z]({dir}/folder.png) ![w](https://x.test/a.png) ![rel](shots/a.png)");
        let got = capture(r, "s_reply01", &text);
        let srcs: Vec<_> = got.iter().map(|i| (i.src.clone(), i.id.is_some())).collect();
        assert_eq!(srcs, [(format!("{dir}/a.png"), true), (format!("{dir}/b (1) 图.JPG"), true), (format!("{dir}/old.png"), false)]);
        let id = got[0].id.clone().unwrap();
        assert_eq!(lookup(r, "s_reply01", &id).unwrap().meta.name, "a.png");

        // Overwritten and deleted originals do not change what the reply shows.
        fs::write(shots.path().join("a.png"), [PNG, b"new"].concat()).unwrap();
        let later = capture(r, "s_reply01", &format!("![]({dir}/a.png)"));
        assert_ne!(later[0].id.as_ref(), Some(&id));
        drop(shots);
        assert_eq!(serve(r, &format!("s_reply01/{id}")).unwrap().bytes, PNG);
        assert!(capture(r, "../x", &text).is_empty());
    }

    #[test]
    fn links_are_read_as_they_are_written() {
        let (root, shots) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(shots.path().join("a b.png"), PNG).unwrap();
        let src = format!("file://{}/a%20b.png", shots.path().display());
        #[cfg(unix)]
        assert!(capture(root.path(), "s_reply01", &format!("[a]({src})"))[0].id.is_some());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(shots.path().join("a b.png"), shots.path().join("link.png")).unwrap();
            assert!(capture(root.path(), "s_reply01", &format!("[a]({}/link.png)", shots.path().display()))[0].id.is_some());
        }
        for share in ["//server/share/a.png", "file:////server/share/a.png", "file:///%2Fserver/a.png", "file://localhost//server/a.png"] {
            assert!(capture(root.path(), "s_reply01", &format!("![a]({share})")).is_empty(), "{share} {src}");
        }
    }

    #[test]
    fn old_replies_get_their_pictures_once() {
        let (root, shots) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (r, dir) = (root.path(), shots.path().to_string_lossy().replace('\\', "/"));
        fs::write(shots.path().join("a.png"), PNG).unwrap();
        let shot = format!("[a.png]({dir}/a.png)");
        session_store::seed_chat(r, json!({"id": "s_old001", "domain": "all", "messages": [
            {"role": "user", "content": shot, "at": "t"}, {"role": "assistant", "content": shot, "at": "t", "from_the_future": 1},
            {"role": "assistant", "content": "nothing.png here", "at": "t"},
        ]}));
        session_store::seed_runner(r, "rs-agy-1", json!({"state": "completed"}), vec![json!({"role": "assistant", "text": shot})], vec![]);
        backfill(r);
        let chat = session_store::chat::load(r, "s_old001").unwrap().unwrap().messages;
        assert_eq!(chat.iter().map(|m| m.images.len()).collect::<Vec<_>>(), [0, 1, 0]);
        let raw = session_store::read(r, |c| c.query_row("SELECT payload FROM chat_messages WHERE seq=2", [], |x| x.get::<_, String>(0)).map_err(session_store::sql_err)).unwrap();
        assert!(raw.contains("\"from_the_future\":1"), "{raw}");
        let task = session_store::runner::messages(r, "rs-agy-1", None).unwrap();
        let id = task[0].images[0].id.clone().unwrap();
        assert!(lookup(r, "rs-agy-1", &id).is_some());
        assert!(stored::pending(r).unwrap().is_empty());
    }
}
