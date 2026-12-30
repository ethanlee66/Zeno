//! Cross-platform filesystem primitives: intent-based permissions, symlink-safe regular reads,
//! opaque file fingerprints, privilege-free view linking, and time-bounded directory sizing.
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::Path,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
#[cfg(windows)]
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};

/// Opaque platform-specific metadata fingerprint used for file-cache invalidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFingerprint {
    a: u64,
    b: u64,
    c: i64,
    d: i64,
}

pub fn file_fingerprint(meta: &fs::Metadata) -> FileFingerprint {
    #[cfg(unix)]
    {
        FileFingerprint { a: meta.dev(), b: meta.ino(), c: meta.ctime(), d: meta.ctime_nsec() }
    }
    #[cfg(windows)]
    {
        FileFingerprint {
            a: meta.file_attributes() as u64,
            b: meta.creation_time(),
            c: meta.last_write_time() as i64,
            d: meta.file_size() as i64,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        FileFingerprint { a: 0, b: 0, c: 0, d: 0 }
    }
}

/// Stable `(device, inode)`-like deduplication key for a file's metadata.
pub fn file_inode_key(meta: &fs::Metadata) -> (u64, u64) {
    let fp = file_fingerprint(meta);
    (fp.a, fp.b)
}

pub fn set_private_file(path: &Path) {
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub fn set_file_private(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        file.set_permissions(fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

pub fn set_private_dir(path: &Path) {
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub fn set_readonly(path: &Path) {
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o444));
    }
    #[cfg(not(unix))]
    {
        if let Ok(mut perms) = fs::metadata(path).map(|m| m.permissions()) {
            perms.set_readonly(true);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

/// Marks a generated script executable on Unix (0755); no-op on Windows.
pub fn set_executable(path: &Path) {
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o755));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

/// Preserves existing Unix file mode (defaulting to `0o644`) on a newly written temp file.
pub fn copy_mode_or_default(existing: &Path, target: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        let mode = fs::metadata(existing)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o644);
        target.set_permissions(fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (existing, target);
        Ok(())
    }
}

/// Flushes a directory entry on Unix. Windows forbids `File::open(dir)`, so this is a no-op there.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir).and_then(|f| f.sync_all())
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

pub fn create_new_private(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Opens a regular file for reading without following symlinks / reparse points.
pub fn open_regular_nofollow(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        opts.custom_flags(libc::O_NOFOLLOW);
        opts.open(path)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let f = opts.open(path)?;
        let md = f.metadata()?;
        if (md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 || !md.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "refused symlink or non-regular file"));
        }
        Ok(f)
    }
    #[cfg(not(any(unix, windows)))]
    {
        opts.open(path)
    }
}

pub fn file_identity_matches(md: &fs::Metadata, fmd: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        fmd.ino() == md.ino() && fmd.dev() == md.dev() && fmd.is_file()
    }
    #[cfg(windows)]
    {
        fmd.is_file()
            && fmd.file_size() == md.file_size()
            && fmd.creation_time() == md.creation_time()
            && fmd.last_write_time() == md.last_write_time()
    }
    #[cfg(not(any(unix, windows)))]
    {
        fmd.is_file() && fmd.len() == md.len() && fmd.modified().ok() == md.modified().ok()
    }
}

pub fn binding_file_safe(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        meta.file_type().is_file()
            && meta.uid() == unsafe { libc::geteuid() }
            && (meta.permissions().mode() & 0o077) == 0
    }
    #[cfg(not(unix))]
    {
        meta.file_type().is_file()
    }
}

/// Links `target` into a read-only scoped view at `link` without requiring Windows Administrator privileges.
pub fn link_view_entry(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(windows)]
    {
        if target.is_dir() {
            junction::create(target, link)
        } else {
            fs::hard_link(target, link).or_else(|_| fs::copy(target, link).map(|_| ()))
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link);
        Err(io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))
    }
}

/// Removes a view directory created by [`link_view_entry`], deleting NTFS junctions explicitly on Windows first.
pub fn remove_view_dir(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        fn clear_junctions(dir: &Path) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for entry in rd.flatten() {
                let p = entry.path();
                if junction::exists(&p).unwrap_or(false) {
                    let _ = junction::delete(&p);
                    let _ = fs::remove_dir(&p);
                } else if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                    clear_junctions(&p);
                }
            }
        }
        clear_junctions(path);
    }
    fs::remove_dir_all(path)
}

/// Bounded recursive directory size walk (without following symlinks). Returns `None` if `timeout` elapses.
pub fn dir_size_bytes(path: &Path, max_entries: usize, timeout: Duration) -> Option<u64> {
    let deadline = Instant::now() + timeout;
    let (mut total, mut seen, mut stack) = (0u64, 0usize, vec![path.to_path_buf()]);
    while let Some(cur) = stack.pop() {
        seen += 1;
        if seen > max_entries {
            break;
        }
        if (seen & 0xff) == 0 && Instant::now() >= deadline {
            return None;
        }
        let Ok(m) = fs::symlink_metadata(&cur) else { continue };
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&cur) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        } else {
            total += m.len();
        }
    }
    Some(total)
}
