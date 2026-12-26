//! Cheap answers to the questions the refresh path puts to the file system.
//!
//! Every refresh asks the same things again: which session folders exist,
//! whether each one holds a log, and whether that log has changed. Asked the
//! obvious way — a glob, then a read — that is a system call or two per
//! folder, and a CLI that leaves a thousand empty session folders behind
//! makes it the slowest part of a refresh. So this is done with directory
//! listings, which on Windows say what each entry is and when it was last
//! written without another call per entry.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Enough of a file's or a folder's state to know when it has to be read
/// again. Equal stamps mean the file is taken to be unchanged — which holds
/// for the append-only session logs, where a new line always moves the
/// length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    /// Length in bytes. A folder's is not meaningful on its own; it can only
    /// ever give one more reason to look again.
    len: u64,
    mtime: Option<SystemTime>,
}

impl Stamp {
    /// For tests, which can't set a file's times and so build stamps by hand.
    #[cfg(test)]
    pub(super) fn new(len: u64, mtime: Option<SystemTime>) -> Self {
        Self { len, mtime }
    }

    /// From metadata already in hand.
    pub(super) fn of(meta: &Metadata) -> Self {
        Self {
            len: meta.len(),
            mtime: meta.modified().ok(),
        }
    }

    /// When the file was last written, if known.
    pub(super) fn modified(&self) -> Option<SystemTime> {
        self.mtime
    }

    /// When the file was last written, in whole seconds since the epoch.
    pub(super) fn modified_secs(&self) -> u64 {
        self.mtime
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs())
    }
}

/// `path`'s stamp, or `None` when there is nothing there to read.
pub(super) fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = match std::fs::symlink_metadata(path) {
        // A link stands for its target, as it always did for the reader.
        Ok(meta) if meta.file_type().is_symlink() => std::fs::metadata(path).ok()?,
        Ok(meta) => meta,
        Err(_) => return None,
    };
    Some(Stamp::of(&meta))
}

/// Every folder directly inside `root`, each with its stamp, in name order.
/// Nothing when `root` is missing or can't be listed.
pub(super) fn subdirs(root: &Path) -> Vec<(PathBuf, Stamp)> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, Stamp)> = entries
        .flatten()
        .filter_map(|entry| {
            // The listing already says what each entry is. Only a link needs
            // a second look to learn what it points at.
            let meta = match entry.file_type() {
                Ok(kind) if kind.is_dir() => entry.metadata().ok()?,
                Ok(kind) if kind.is_symlink() => std::fs::metadata(entry.path()).ok()?,
                _ => return None,
            };
            if !meta.is_dir() {
                return None;
            }
            Some((entry.path(), Stamp::of(&meta)))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[(PathBuf, Stamp)]) -> Vec<String> {
        entries
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    /// What the glob the readers used returns for `root/*`, as names.
    fn globbed(root: &Path) -> Vec<String> {
        let pattern = super::super::glob_under(root, "*");
        let mut names: Vec<String> = glob::glob(&pattern)
            .unwrap()
            .flatten()
            .filter(|p| p.is_dir())
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn subdirs_matches_the_glob_it_replaces() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::create_dir_all(root.join("a").join("nested")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("file"), "x").unwrap();
        std::fs::write(root.join("b").join("state.json"), "{}").unwrap();
        // A folder nested one level down isn't a direct subfolder, and a
        // dot-name is as good as any other.
        assert_eq!(names(&subdirs(&root)), [".hidden", "a", "b"]);
        assert_eq!(globbed(&root), [".hidden", "a", "b"]);
    }

    #[test]
    fn subdirs_of_an_empty_or_missing_root_is_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(subdirs(&empty).is_empty());
        assert!(subdirs(&tmp.path().join("nope")).is_empty());
        // A file where a folder was expected.
        std::fs::write(tmp.path().join("a-file"), "x").unwrap();
        assert!(subdirs(&tmp.path().join("a-file")).is_empty());
    }

    #[test]
    fn subdirs_follow_a_link_to_a_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir_all(root.join("real")).unwrap();
        let link = root.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("real"), &link).unwrap();
        #[cfg(windows)]
        {
            // Needs a privilege or developer mode; when it can't be made, the
            // case simply isn't exercised here.
            if std::os::windows::fs::symlink_dir(root.join("real"), &link).is_err() {
                return;
            }
        }
        assert_eq!(names(&subdirs(&root)), ["link", "real"]);
        assert_eq!(globbed(&root), ["link", "real"]);
    }

    #[test]
    fn stamp_of_reads_a_file_and_nothing_else() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("log.jsonl");
        std::fs::write(&path, "abc").unwrap();
        let stamp = stamp_of(&path).unwrap();
        assert_eq!(stamp.len, 3);
        assert!(stamp.mtime.is_some());
        assert_eq!(stamp_of(&tmp.path().join("nope")), None);
    }

    #[test]
    fn modified_secs_survive_a_stamp_before_the_epoch() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("log");
        std::fs::write(&path, "x").unwrap();
        // Can't set an mtime portably, so exercise the fallback directly.
        let stamp = Stamp {
            len: 0,
            mtime: Some(SystemTime::UNIX_EPOCH - std::time::Duration::from_secs(5)),
        };
        assert_eq!(stamp.modified_secs(), 0);
        assert!(stamp_of(&path).unwrap().modified_secs() > 1_600_000_000);
    }
}
