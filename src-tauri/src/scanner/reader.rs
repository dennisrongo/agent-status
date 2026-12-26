//! Line-by-line byte reading for the session logs the scanner walks.
//!
//! The logs run to hundreds of MB and come up again on every refresh, yet
//! all the scanner needs from most lines is a substring test. `read_to_string`
//! validates a whole file as UTF-8 before the first line is seen and
//! `BufRead::lines` allocates a `String` per line, so both are paid on bytes
//! that are then thrown away. This reader hands out one line at a time as raw
//! bytes, straight out of its read buffer where possible, and allocates only
//! when a single line is longer than that buffer.

use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use memchr::memchr;

/// Read-ahead for the underlying file. Session-log lines average tens of KB,
/// so the 8 KB `BufReader` default would spend a visible share of its time
/// refilling.
const BUFFER_BYTES: usize = 1 << 20;

pub(super) struct LineReader<R> {
    inner: BufReader<R>,
    /// Bytes of the line last returned that still sit in `inner`'s buffer.
    /// They are consumed on the next call so the returned slice can borrow
    /// the buffer instead of being copied out.
    pending: usize,
    /// Holds a line that straddled a buffer refill.
    spilled: Vec<u8>,
    /// File offset of the next byte `inner` will hand out.
    consumed: u64,
    /// File offset just past the last `\n` handed out. Everything before it
    /// is final in an append-only log; the bytes after it may still be
    /// mid-write.
    complete: u64,
}

impl<R: Read + Seek> LineReader<R> {
    pub(super) fn new(read: R) -> Self {
        Self {
            inner: BufReader::with_capacity(BUFFER_BYTES, read),
            pending: 0,
            spilled: Vec::new(),
            consumed: 0,
            complete: 0,
        }
    }

    /// Continue at `offset`, which must sit just after a `\n`: everything
    /// before it counts as read and complete. Seeks the file itself, so this
    /// is the one thing to call on a freshly built reader before reading.
    pub(super) fn start_at(mut self, offset: u64) -> io::Result<Self> {
        self.inner.get_mut().seek(SeekFrom::Start(offset))?;
        self.consumed = offset;
        self.complete = offset;
        Ok(self)
    }

    /// Byte offset just past the last `\n` handed out. A file's final line
    /// has none while it is still being written, so it is left out here.
    pub(super) fn complete_offset(&self) -> u64 {
        self.complete
    }

    /// Next line, with the same semantics as `str::lines`: the `\n` or
    /// `\r\n` is dropped, and a final line with no `\n` is returned too.
    ///
    /// The bytes borrow from the reader and are invalidated by the next call.
    pub(super) fn next_line(&mut self) -> io::Result<Option<Line<'_>>> {
        self.inner.consume(std::mem::take(&mut self.pending));
        self.spilled.clear();
        // What the loop found. It only reports; it must not hand a buffer
        // borrow out, because a returned borrow lives as long as `self` and
        // would still be alive at the next refill.
        enum Found {
            /// A whole line, still at the front of the read buffer. Its length
            /// excludes the `\n`.
            InBuffer(usize),
            /// A whole line assembled in `spilled`.
            Assembled,
            Eof,
        }
        let found = loop {
            let buf = self.inner.fill_buf()?;
            let Some(nl) = memchr(b'\n', buf) else {
                if buf.is_empty() {
                    break Found::Eof;
                }
                // No line end yet: keep what we have and refill.
                self.spilled.extend_from_slice(buf);
                let n = buf.len();
                self.inner.consume(n);
                self.consumed += n as u64;
                continue;
            };
            self.complete = self.consumed + nl as u64 + 1;
            self.consumed += nl as u64 + 1;
            if self.spilled.is_empty() {
                self.pending = nl + 1;
                break Found::InBuffer(nl);
            }
            self.spilled.extend_from_slice(&buf[..nl]);
            self.inner.consume(nl + 1);
            if self.spilled.last() == Some(&b'\r') {
                self.spilled.pop();
            }
            break Found::Assembled;
        };
        Ok(match found {
            Found::InBuffer(nl) => Some(Line {
                bytes: trim_cr(&self.inner.buffer()[..nl]),
                terminated: true,
            }),
            Found::Assembled => Some(Line {
                bytes: self.spilled.as_slice(),
                terminated: true,
            }),
            Found::Eof if self.spilled.is_empty() => None,
            // A last line with no `\n`.
            Found::Eof => Some(Line {
                bytes: self.spilled.as_slice(),
                terminated: false,
            }),
        })
    }
}

/// One line of a file, without its ending.
pub(super) struct Line<'a> {
    pub bytes: &'a [u8],
    /// Whether a `\n` ended it. The last line of a file being written to has
    /// none yet, and may still grow.
    pub terminated: bool,
}

/// Drop the `\r` of a `\r\n` ending. A lone `\r` is part of the line.
fn trim_cr(line: &[u8]) -> &[u8] {
    match line.last() {
        Some(b'\r') => &line[..line.len() - 1],
        _ => line,
    }
}

/// Call `visit` with every line of `path` as bytes, without its line ending.
/// A file that can't be opened, or a read error part-way, simply stops the
/// visit — the same silent stop the `BufRead::lines` loop it replaced had.
pub(super) fn for_each_line(path: &Path, mut visit: impl FnMut(&[u8])) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut reader = LineReader::new(file);
    while let Ok(Some(line)) = reader.next_line() {
        visit(line.bytes);
    }
}

/// Whether `needle` occurs in `haystack`. A plain byte search, which is all
/// the scanners' pre-filters need: their needles are ASCII JSON keys.
pub(super) fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(haystack, needle).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collect the lines a reader hands out for `bytes`, reading through a
    /// buffer of `cap` bytes so a test can force lines to straddle refills.
    fn lines_of(bytes: &[u8], cap: usize) -> Vec<Vec<u8>> {
        let mut reader = LineReader {
            inner: BufReader::with_capacity(cap, std::io::Cursor::new(bytes.to_vec())),
            pending: 0,
            spilled: Vec::new(),
            consumed: 0,
            complete: 0,
        };
        let mut out = Vec::new();
        while let Some(line) = reader.next_line().unwrap() {
            out.push(line.bytes.to_vec());
        }
        // Everything up to and including the last `\n` is final; a trailing
        // line without one is not.
        let final_bytes = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        assert_eq!(reader.complete_offset(), final_bytes as u64);
        out
    }

    #[test]
    fn lines_match_str_lines() {
        // Every buffer size, so endings land at every offset relative to a
        // refill — including a `\r` that ends one buffer and its `\n` the next.
        for cap in [1, 2, 3, 5, 8, 64] {
            for src in [
                &b""[..],
                b"\n",
                b"\n\n",
                b"a",
                b"a\n",
                b"a\r\nb\r\n",
                b"a\n\nb",
                b"a\nb",
                // A lone `\r` is content, not an ending.
                b"a\r",
                b"a\r\r\n",
                "héllo→\n".as_bytes(),
            ] {
                let expected: Vec<Vec<u8>> = String::from_utf8(src.to_vec())
                    .unwrap()
                    .lines()
                    .map(|l| l.as_bytes().to_vec())
                    .collect();
                let got = lines_of(src, cap);
                assert_eq!(got, expected, "cap={cap} src={src:?}");
            }
        }
    }

    /// The next line as `(bytes, terminated)`, the two things a caller needs.
    fn next(
        reader: &mut LineReader<std::io::Cursor<Vec<u8>>>,
    ) -> Option<(&[u8], bool)> {
        reader
            .next_line()
            .unwrap()
            .map(|line| (line.bytes, line.terminated))
    }

    #[test]
    fn complete_offset_stops_before_an_unfinished_line() {
        let mut reader = LineReader {
            inner: BufReader::with_capacity(16, std::io::Cursor::new(b"first\nsecond\npartial".to_vec())),
            pending: 0,
            spilled: Vec::new(),
            consumed: 0,
            complete: 0,
        };
        assert_eq!(next(&mut reader), Some((&b"first"[..], true)));
        assert_eq!(reader.complete_offset(), 6);
        assert_eq!(next(&mut reader), Some((&b"second"[..], true)));
        assert_eq!(reader.complete_offset(), 13);
        // The trailing line has no `\n`, so it isn't final yet.
        assert_eq!(next(&mut reader), Some((&b"partial"[..], false)));
        assert_eq!(reader.complete_offset(), 13);
        assert_eq!(next(&mut reader), None);
        assert_eq!(reader.complete_offset(), 13);
    }

    #[test]
    fn start_at_counts_offsets_from_the_seek_point() {
        let mut reader = LineReader::new(std::io::Cursor::new(b"skip\nc\r\n".to_vec()))
            .start_at(5)
            .unwrap();
        assert_eq!(
            reader.next_line().unwrap().map(|line| line.bytes),
            Some(&b"c"[..])
        );
        // "skip\nc\r\n" is 8 bytes, and the `\n` is the last of them.
        assert_eq!(reader.complete_offset(), 8);
        assert_eq!(reader.next_line().unwrap().map(|line| line.bytes), None);
    }

    #[test]
    fn a_line_longer_than_the_buffer_is_assembled_whole() {
        let long = vec![b'x'; 70_000];
        let mut src = b"before\n".to_vec();
        src.extend_from_slice(&long);
        src.extend_from_slice(b"\r\nafter\n");
        let got = lines_of(&src, 1024);
        assert_eq!(got, vec![b"before".to_vec(), long, b"after".to_vec()]);
    }

    #[test]
    fn for_each_line_visits_bytes_and_tolerates_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        std::fs::write(&path, "one\r\ntwo\nthree").unwrap();
        let mut seen = Vec::new();
        for_each_line(&path, |line| seen.push(String::from_utf8(line.to_vec()).unwrap()));
        assert_eq!(seen, ["one", "two", "three"]);

        let mut n = 0;
        for_each_line(&dir.path().join("nope"), |_| n += 1);
        assert_eq!(n, 0);
    }

    #[test]
    fn contains_is_a_byte_substring_test() {
        assert!(contains(br#"{"usage":1}"#, b"\"usage\""));
        assert!(!contains(br#"{"usagex":1}"#, b"\"usage\""));
        assert!(contains("héllo→".as_bytes(), "llo→".as_bytes()));
    }
}
