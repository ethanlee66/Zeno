//! Message files of `chat_rows::KINDS` that both spaces of a merge have.
use super::{*, steps::archive_path};

/// Where a file of a chat source (`chat_rows::KINDS`) goes when the target has one of that name: readers look at every
/// directory below `<inbox>/<kind>`, so both days stay readable without rewriting the target's.
pub(super) fn merged_path(run: &Run, dst: &Path) -> Option<PathBuf> {
    let kind = dst.strip_prefix(run.path(&run.ctx.into_inbox)).ok()?.components().next()?;
    crate::base::chat_rows::of_kind(kind.as_os_str().to_str()?)?;
    let dir = dst.parent()?.join(format!("merged-{}-{}", run.ctx.from, run.ctx.stamp));
    Some(dir.join(dst.file_name()?))
}
/// Moves the source's file `src` that collides with `dst` there, else to the archive.
pub(super) fn keep(run: &mut Run, (src, dst): (PathBuf, PathBuf)) -> util::Result<()> {
    let Some(to) = merged_path(run, &dst) else { return archive_path(run, &src).map(|_| ()) };
    move_merge(&src, &to, run.live, &mut vec![])
}
