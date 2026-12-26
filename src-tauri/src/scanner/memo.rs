//! Results of reading a file, kept while the file stays as it was.
//!
//! The refresh path reads the same logs again on every tick, and almost none
//! of them have changed: a finished Codex rollout or Copilot event log is
//! never written to again. A [`Memos`] remembers each read by path together
//! with the file's [`Stamp`], so the next scan can tell from one `stat` that
//! it already holds the answer.
//!
//! Two things make that safe. The readers only memo a read that depends on
//! nothing but the file's bytes. And a stamp that repeats means the file is
//! taken to be unchanged, which holds for the append-only session logs — a
//! new line always moves the length.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::files::Stamp;

/// Reads of one kind of file, by path. One scan is one pass: call
/// [`begin_pass`](Self::begin_pass) before reading and
/// [`end_pass`](Self::end_pass) after, and anything not read during the pass
/// is dropped — a log the scan has stopped looking at stops being remembered.
pub(super) struct Memos<T> {
    entries: HashMap<PathBuf, Entry<T>>,
    /// Counts passes.
    pass: u64,
}

struct Entry<T> {
    stamp: Stamp,
    /// The pass this entry was last used in.
    seen: u64,
    value: T,
}

impl<T> Memos<T> {
    /// For tests; a scan's cache gets its memos with `Default`.
    #[cfg(test)]
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn begin_pass(&mut self) {
        self.pass += 1;
    }

    pub(super) fn end_pass(&mut self) {
        let pass = self.pass;
        self.entries.retain(|_, entry| entry.seen == pass);
    }

    pub(super) fn get(&mut self, path: &Path, stamp: Stamp) -> Option<&T> {
        let pass = self.pass;
        self.entries
            .get_mut(path)
            .filter(|entry| entry.stamp == stamp)
            .map(|entry| {
                entry.seen = pass;
                &entry.value
            })
    }

    pub(super) fn insert(&mut self, path: &Path, stamp: Stamp, value: T) {
        self.entries.insert(
            path.to_path_buf(),
            Entry {
                stamp,
                seen: self.pass,
                value,
            },
        );
    }
}

impl<T> Default for Memos<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            pass: 0,
        }
    }
}

/// `read`'s result for `path`, remembered under `stamp` until the file
/// changes.
pub(super) fn remembered<T: Clone>(
    memos: &mut Memos<T>,
    path: &Path,
    stamp: Stamp,
    read: impl FnOnce() -> T,
) -> T {
    if let Some(value) = memos.get(path, stamp) {
        return value.clone();
    }
    let value = read();
    memos.insert(path, stamp, value.clone());
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::SystemTime;

    fn stamp(len: u64, secs: u64) -> Stamp {
        Stamp::new(
            len,
            Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)),
        )
    }

    #[test]
    fn a_repeated_stamp_is_served_without_reading() {
        let mut memos = Memos::new();
        let path = Path::new("/logs/a.jsonl");
        let reads = Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            "parsed"
        };

        memos.begin_pass();
        assert_eq!(remembered(&mut memos, path, stamp(10, 1), read), "parsed");
        assert_eq!(remembered(&mut memos, path, stamp(10, 1), read), "parsed");
        assert_eq!(reads.get(), 1, "the second ask was answered from the memo");

        // Either half of the stamp moving means the file did.
        assert_eq!(remembered(&mut memos, path, stamp(11, 1), read), "parsed");
        assert_eq!(remembered(&mut memos, path, stamp(10, 2), read), "parsed");
        assert_eq!(reads.get(), 3);

        // Another path is another file.
        let other = Path::new("/logs/b.jsonl");
        assert_eq!(remembered(&mut memos, other, stamp(10, 2), read), "parsed");
        assert_eq!(reads.get(), 4);
        memos.end_pass();
    }

    #[test]
    fn whatever_a_pass_stops_looking_at_is_forgotten() {
        let mut memos: Memos<u8> = Memos::new();
        let read = || 7;
        let (a, b) = (Path::new("/a"), Path::new("/b"));

        memos.begin_pass();
        remembered(&mut memos, a, stamp(1, 1), read);
        remembered(&mut memos, b, stamp(1, 1), read);
        memos.end_pass();
        assert_eq!(memos.entries.len(), 2);

        // Next pass only `a` comes up.
        memos.begin_pass();
        remembered(&mut memos, a, stamp(1, 1), read);
        memos.end_pass();
        assert_eq!(memos.entries.len(), 1);
        assert!(memos.entries.contains_key(a));

        // And a pass that reads nothing empties it.
        memos.begin_pass();
        memos.end_pass();
        assert!(memos.entries.is_empty());
    }

    #[test]
    fn a_forgotten_entry_is_read_again() {
        let mut memos = Memos::new();
        let path = Path::new("/a");
        let mut reads = 0;
        let mut read = || {
            reads += 1;
            reads
        };
        memos.begin_pass();
        assert_eq!(remembered(&mut memos, path, stamp(1, 1), &mut read), 1);
        memos.end_pass();
        memos.begin_pass();
        memos.end_pass();
        memos.begin_pass();
        assert_eq!(remembered(&mut memos, path, stamp(1, 1), &mut read), 2);
        memos.end_pass();
    }

    #[test]
    fn a_memo_holds_whatever_the_read_returned_including_nothing() {
        // A read that finds nothing — an unreadable file, an archived session —
        // is a result like any other, and is not retried until the file moves.
        let mut memos: Memos<Option<u8>> = Memos::new();
        let path = Path::new("/gone");
        let mut reads = 0;
        let mut read = || {
            reads += 1;
            None
        };
        memos.begin_pass();
        assert_eq!(remembered(&mut memos, path, stamp(0, 0), &mut read), None);
        assert_eq!(remembered(&mut memos, path, stamp(0, 0), &mut read), None);
        assert_eq!(reads, 1);
        memos.end_pass();
    }
}
