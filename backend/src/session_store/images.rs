//! Stored replies that still lack their pictures (`chat_attachments::reply_images::backfill`).
use super::{read, sql_err, to_text, write};
use crate::{chat_attachments::reply_images::ReplyImage, util::Result};
use rusqlite::params;
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Table { Chat, Runner }

#[derive(Debug)]
pub(crate) struct Row { table: Table, rowid: i64, pub(crate) session: String, pub(crate) text: String }

/// Messages the owner did not write, without an `images` field, whose text names a picture file. The conversation a
/// chat runs in (`chat-…`) is left out: its replies are stored with the chat.
pub(crate) fn pending(root: &Path) -> Result<Vec<Row>> {
    const NAMED: &str = "role<>'user' AND json_type(payload, '$.images') IS NULL AND \
        (payload LIKE '%.png%' OR payload LIKE '%.jpg%' OR payload LIKE '%.jpeg%' OR payload LIKE '%.gif%' OR payload LIKE '%.webp%')";
    read(root, |c| {
        let mut out = vec![];
        for (table, sql) in [
            (Table::Chat, format!("SELECT id, session_id, coalesce(json_extract(payload, '$.content'), '') FROM chat_messages WHERE {NAMED}")),
            (Table::Runner, format!("SELECT id, session_id, coalesce(json_extract(payload, '$.text'), '') FROM runner_messages WHERE session_id NOT LIKE 'chat-%' AND {NAMED}")),
        ] {
            let mut st = c.prepare(&sql).map_err(sql_err)?;
            let rows = st.query_map([], |r| Ok(Row { table, rowid: r.get(0)?, session: r.get(1)?, text: r.get(2)? })).map_err(sql_err)?;
            for row in rows { out.push(row.map_err(sql_err)?); }
        }
        Ok(out)
    })
}

/// Stores the pictures of one message; an empty list too, so that it is not looked at again.
pub(crate) fn set(root: &Path, row: &Row, images: &[ReplyImage]) -> Result<()> {
    let sql = match row.table {
        Table::Chat => "UPDATE chat_messages SET payload=json_set(payload, '$.images', json(?2)) WHERE id=?1 AND json_type(payload, '$.images') IS NULL",
        Table::Runner => "UPDATE runner_messages SET payload=json_set(payload, '$.images', json(?2)) WHERE id=?1 AND json_type(payload, '$.images') IS NULL",
    };
    let list = to_text(&images)?;
    write(root, |c| c.execute(sql, params![row.rowid, list]).map(|_| ()).map_err(sql_err))
}
