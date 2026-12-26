//! Claude Code session logs: `~/.claude/projects/**/*.jsonl`.
//!
//! This is by far the largest local source — a busy week runs to several GB —
//! and it used to be re-read in full on every refresh. Three things keep a
//! refresh cheap:
//!
//! * Lines are scanned as bytes and a substring test picks out the few that
//!   carry `message.usage` (≈4% of the bytes in practice), so nothing is
//!   decoded or allocated for the rest.
//! * Those lines go through a typed, borrow-first parse. Any line that isn't
//!   the plain shape fails it and is re-read through the original
//!   `serde_json::Value` path instead, so a fast read can never disagree with
//!   a full one.
//! * [`ClaudeCache`] remembers, per file, how far it has read. Claude Code only
//!   appends, so an unchanged file costs a `stat` and a grown one is read
//!   from where the last refresh stopped.
//!
//! Records always come back in file order, lines in order within a file. The
//! cross-file dedupe and the floating-point sums downstream both depend on
//! that, so nothing here may reorder, merge or filter them.
//!
//! One deliberate difference from the read this replaced: a line that isn't
//! valid UTF-8 is skipped on its own. Nothing here validates a whole file,
//! so one bad byte — a multi-byte character cut off mid-write — costs its
//! line, not every session that shares its log.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use serde::Deserialize;

use super::reader::LineReader;
use super::{family_of, price, Record};

/// The JSON key that marks a line worth parsing.
const USAGE_NEEDLE: &[u8] = b"\"usage\"";

/// Bytes remembered at the start of a file and just before where reading
/// stopped. Both are read back before anything is appended to a cached
/// prefix; either differing means the file was rewritten under its name.
const FINGERPRINT_BYTES: u64 = 64;

/// Below this much new data a refresh stays on the calling thread — starting
/// a worker costs more than it would save.
const MIN_BYTES_PER_WORKER: u64 = 8 << 20;

/// The most workers one scan uses, however many cores the machine has. This
/// runs behind a menubar icon, and a first read shouldn't take the whole CPU.
const MAX_WORKERS: usize = 8;

/// How far the last scan read into each Claude log, and what it found there.
/// The scanner's `ScanCache` owns one; see [`read_records`].
#[derive(Default)]
pub(super) struct ClaudeCache {
    files: HashMap<PathBuf, CachedFile>,
}

/// One file's reading position and everything parsed before it.
struct CachedFile {
    /// Byte offset just past the last `\n` read.
    consumed: u64,
    mtime: Option<SystemTime>,
    head: Vec<u8>,
    seam: Vec<u8>,
    /// Records of every finished line.
    records: Vec<CachedRecord>,
    /// Records of whatever follows the last `\n`: a last line a writer may
    /// still be in the middle of. It is never extended, only read again —
    /// kept so that an unchanged file needs no read at all.
    tail: Vec<CachedRecord>,
}

/// A parsed `message.usage` line and the identity it dedupes on.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CachedRecord {
    /// `message.id` and `requestId` when the line carried both. A line
    /// missing either is always kept.
    pub key: Option<(Arc<str>, Arc<str>)>,
    pub record: Record,
}

/// Every Claude record under a root, in file order. Borrows from the cache
/// that holds them, so a refresh moves nothing but the files that changed.
pub(super) struct Records<'a> {
    /// One slice per log, in the order the logs are read.
    logs: Vec<&'a [CachedRecord]>,
    /// How many logs were found, whether or not they could be read.
    found: usize,
}

impl<'a> Records<'a> {
    /// Logs found under the root.
    pub(super) fn found(&self) -> usize {
        self.found
    }

    /// Records across every log.
    pub(super) fn len(&self) -> usize {
        self.logs.iter().map(|log| log.len()).sum()
    }

    /// Every record, in file order and in line order within a file.
    pub(super) fn iter(&self) -> impl Iterator<Item = &'a CachedRecord> + '_ {
        self.logs.iter().flat_map(|log| log.iter())
    }
}

/// A file that needs reading this refresh.
struct Job {
    /// Where the file's result goes in the scan's file order.
    index: usize,
    path: PathBuf,
    len: u64,
    mtime: Option<SystemTime>,
    /// What the cache had for it, if anything.
    prev: Option<CachedFile>,
}

impl Job {
    /// Bytes reading this will touch, as far as can be told up front.
    fn cost(&self) -> u64 {
        match &self.prev {
            Some(prev) if self.len > prev.consumed => self.len - prev.consumed,
            _ => self.len,
        }
    }
}

/// What the cache says about every log file under a root right now.
struct Plan {
    files: Vec<PathBuf>,
    /// Per file: the finished entry, when nothing needs reading.
    slots: Vec<Option<CachedFile>>,
    /// Files that do need reading.
    jobs: Vec<Job>,
    /// Bytes those jobs will read, as far as can be told up front.
    unread: u64,
}

/// Read every Claude session log under `root`, reusing `cache` for the files
/// that haven't changed since it was last filled. The records come back in
/// file order, borrowed from the cache that now holds them.
pub(super) fn read_records<'a>(root: &Path, cache: &'a mut ClaudeCache) -> Records<'a> {
    let mut plan = plan(root, cache);
    for (index, file) in read_files(std::mem::take(&mut plan.jobs), plan.unread) {
        plan.slots[index] = file;
    }
    // Rebuild the cache from the files that exist now: an entry that lost its
    // file, or couldn't be read this time, drops out with the rest.
    cache.files.clear();
    for (index, slot) in plan.slots.into_iter().enumerate() {
        if let Some(file) = slot {
            cache.files.insert(plan.files[index].clone(), file);
        }
    }
    let cache: &ClaudeCache = cache;
    Records {
        logs: plan
            .files
            .iter()
            .filter_map(|path| cache.files.get(path))
            // A file's unfinished last line comes after its finished ones.
            .flat_map(|file| [file.records.as_slice(), file.tail.as_slice()])
            .filter(|log| !log.is_empty())
            .collect(),
        found: plan.files.len(),
    }
}

/// Match every log under `root` against the cache and decide, per file,
/// whether its records can stand, reading should continue from where it
/// stopped, or it has to be read from the start.
fn plan(root: &Path, cache: &mut ClaudeCache) -> Plan {
    let files = find_jsonl(root);
    let mut slots: Vec<Option<CachedFile>> = Vec::with_capacity(files.len());
    let mut jobs = Vec::new();
    let mut unread = 0u64;
    for (index, path) in files.iter().enumerate() {
        // Take the entry out for the duration of the scan. Whatever comes back
        // is put back by `read_records`, so a file that vanished or can't be
        // read contributes nothing — as one that failed `read_to_string`
        // always did — and isn't remembered either.
        let prev = cache.files.remove(path);
        let Some(meta) = std::fs::metadata(path).ok() else {
            slots.push(None);
            continue;
        };
        let len = meta.len();
        let mtime = meta.modified().ok();
        match prev {
            // Same length and timestamp as when it was read: nothing was
            // appended, so its records stand as they are.
            Some(prev) if prev.consumed == len && prev.mtime == mtime => slots.push(Some(prev)),
            prev => {
                unread += len.saturating_sub(prev.as_ref().map_or(0, |p| p.consumed));
                jobs.push(Job { index, path: path.clone(), len, mtime, prev });
                slots.push(None);
            }
        }
    }
    Plan { files, slots, jobs, unread }
}

/// Read every job, on as many threads as the volume warrants. Results carry
/// their file's index, so the order threads finish in doesn't matter.
fn read_files(jobs: Vec<Job>, unread: u64) -> Vec<(usize, Option<CachedFile>)> {
    let workers = worker_count_of(unread, jobs.len());
    read_with(jobs, workers)
}

fn read_with(jobs: Vec<Job>, workers: usize) -> Vec<(usize, Option<CachedFile>)> {
    if workers <= 1 {
        return jobs.into_iter().map(|job| (job.index, read_job(job))).collect();
    }
    // Hand the biggest reads out first, round-robin, so every worker gets a
    // fair share of the bytes.
    let mut jobs: Vec<Option<Job>> = jobs.into_iter().map(Some).collect();
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_unstable_by_key(|&i| std::cmp::Reverse(jobs[i].as_ref().map_or(0, |j| j.cost())));
    let mut bands: Vec<Vec<Job>> = (0..workers).map(|_| Vec::new()).collect();
    for (i, slot) in order.into_iter().enumerate() {
        bands[i % workers].push(jobs[slot].take().expect("each job is handed out once"));
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = bands
            .into_iter()
            .map(|band| {
                scope.spawn(move || {
                    band.into_iter()
                        .map(|job| (job.index, read_job(job)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("a scan worker panicked"))
            .collect()
    })
}

/// How many threads to read `bytes` across `files` on.
fn worker_count_of(bytes: u64, files: usize) -> usize {
    let worth = (bytes / MIN_BYTES_PER_WORKER).saturating_add(1) as usize;
    let cpus = std::thread::available_parallelism().map_or(4, |n| n.get());
    cpus.min(MAX_WORKERS).min(files).min(worth)
}

fn read_job(job: Job) -> Option<CachedFile> {
    let Job { index: _, path, len, mtime, prev } = job;
    match prev {
        // The file grew since it was last read: carry on from where that
        // stopped — if the bytes read then are still there.
        Some(prev) if len > prev.consumed => {
            append_tail(&path, prev).or_else(|| read_whole(&path, mtime))
        }
        // Never seen, shrunk, or touched without growing.
        _ => read_whole(&path, mtime),
    }
}

/// Read a whole file into a fresh cache entry.
fn read_whole(path: &Path, mtime: Option<SystemTime>) -> Option<CachedFile> {
    let file = File::open(path).ok()?;
    let project = project_name(path);
    let mut reader = LineReader::new(file);
    let mut records = Vec::new();
    let mut tail = Vec::new();
    if !parse_lines(&mut reader, &project, &mut records, &mut tail) {
        return None;
    }
    let consumed = reader.complete_offset();
    Some(CachedFile {
        consumed,
        mtime,
        head: read_head(path, consumed)?,
        seam: read_seam(path, consumed)?,
        records,
        tail,
    })
}

/// Continue a cached entry from where its last read stopped. `None` when the
/// cached prefix is gone or the read fails — the caller then starts over.
fn append_tail(path: &Path, mut prev: CachedFile) -> Option<CachedFile> {
    let mut file = File::open(path).ok()?;
    if read_at(&mut file, 0, prev.head.len())? != prev.head
        || read_at(&mut file, prev.consumed - prev.seam.len() as u64, prev.seam.len())? != prev.seam
    {
        return None;
    }
    let project = project_name(path);
    let mut reader = LineReader::new(file).start_at(prev.consumed).ok()?;
    if !parse_lines(&mut reader, &project, &mut prev.records, &mut prev.tail) {
        return None;
    }
    prev.consumed = reader.complete_offset();
    prev.seam = read_seam(path, prev.consumed)?;
    Some(prev)
}

/// Up to `len` bytes of an open file starting at `start`. `None` when they
/// can't all be read — the file is shorter than expected.
fn read_at(file: &mut File, start: u64, len: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// The first bytes of a file, never past `end`.
fn read_head(path: &Path, end: u64) -> Option<Vec<u8>> {
    read_at(&mut File::open(path).ok()?, 0, FINGERPRINT_BYTES.min(end) as usize)
}

/// The bytes just before `end` — fewer only at the start of a file.
fn read_seam(path: &Path, end: u64) -> Option<Vec<u8>> {
    let start = end.saturating_sub(FINGERPRINT_BYTES);
    read_at(&mut File::open(path).ok()?, start, (end - start) as usize)
}

/// Read every line through `reader`, keeping the ones that carry usage.
/// A finished line's record goes to `records`; the record of a last line
/// with no `\n` yet goes to `tail`, which is replaced. `false` when a read
/// error cut the file short.
fn parse_lines(
    reader: &mut LineReader<File>,
    project: &Arc<str>,
    records: &mut Vec<CachedRecord>,
    tail: &mut Vec<CachedRecord>,
) -> bool {
    let usage = memchr::memmem::Finder::new(USAGE_NEEDLE);
    let mut interned = Interned::default();
    tail.clear();
    loop {
        let line = match reader.next_line() {
            Ok(Some(line)) => line,
            Ok(None) => return true,
            Err(_) => return false,
        };
        // Cheap reject before the JSON parse — usage-bearing lines are a few
        // percent of a log's bytes.
        if usage.find(line.bytes).is_none() {
            continue;
        }
        if let Some(record) = parse_line(line.bytes, project, &mut interned) {
            if line.terminated {
                records.push(record);
            } else {
                tail.push(record);
            }
        }
    }
}

/// Parse one usage-bearing line into a record, or `None` when it carries
/// nothing countable.
fn parse_line(line: &[u8], project: &Arc<str>, interned: &mut Interned) -> Option<CachedRecord> {
    // The reference path hands the whole line to `serde_json::Value`, which
    // refuses containers nested past its recursion limit — a line this deep
    // has always been skipped. The typed path steps over the fields it
    // doesn't read without that check, so it has to make the refusal itself
    // for the two paths to keep answering alike.
    if too_deep(line) {
        return reference_line(line, project, interned);
    }
    match serde_json::from_slice::<UsageLine<'_>>(line) {
        Ok(parsed) => build_record(parsed, project, interned),
        // Not the plain shape — read it the thorough way.
        Err(_) => reference_line(line, project, interned),
    }
}

/// `serde_json::Value`'s recursion limit: the 128th container nested inside
/// another is where it gives up.
const NESTING_LIMIT: usize = 127;

/// Whether a line might nest deeper than `serde_json::Value` follows.
///
/// Counts opening brackets outside strings and ignores the closing ones, so
/// it can only overestimate the depth. An overestimate sends a line down the
/// reference path, which is never wrong — the reverse would be.
fn too_deep(line: &[u8]) -> bool {
    let mut opens = 0usize;
    let mut rest = line;
    loop {
        let Some(at) = memchr::memchr3(b'"', b'[', b'{', rest) else {
            return false;
        };
        if rest[at] != b'"' {
            opens += 1;
            if opens > NESTING_LIMIT {
                return true;
            }
            rest = &rest[at + 1..];
            continue;
        }
        // A string: nothing in it counts, and a backslash hides the next byte.
        rest = &rest[at + 1..];
        loop {
            let Some(at) = memchr::memchr2(b'"', b'\\', rest) else {
                return false;
            };
            if rest[at] == b'"' {
                rest = &rest[at + 1..];
                break;
            }
            rest = &rest[(at + 2).min(rest.len())..];
        }
    }
}

/// The fields the scanner reads off a line, borrowed straight from its bytes.
/// Everything else — the whole `message.content` array, most of a line — is
/// skipped without being built.
///
/// A line that strays from this shape at all (a non-integer token count, an
/// escaped id, a repeated key, a non-object `message`…) fails to deserialize,
/// which is what sends it down the reference path.
#[derive(Deserialize)]
struct UsageLine<'a> {
    timestamp: Option<&'a str>,
    #[serde(rename = "requestId")]
    request_id: Option<&'a str>,
    #[serde(rename = "sessionId")]
    session_id: Option<&'a str>,
    #[serde(borrow)]
    message: Option<UsageMessage<'a>>,
}

#[derive(Deserialize)]
struct UsageMessage<'a> {
    #[serde(borrow)]
    id: Option<&'a str>,
    #[serde(borrow)]
    model: Option<&'a str>,
    usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
struct TokenUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

/// Turn a successfully deserialized line into a record.
fn build_record(
    parsed: UsageLine<'_>,
    project: &Arc<str>,
    interned: &mut Interned,
) -> Option<CachedRecord> {
    let message = parsed.message?;
    let usage = message.usage?;
    let timestamp = parsed.timestamp?;
    let dt = DateTime::parse_from_rfc3339(timestamp).ok()?.with_timezone(&Utc);
    // Only dedupe when both ids are present, mirroring ccusage.
    let key = match (message.id, parsed.request_id) {
        (Some(id), Some(request)) => Some((
            share(&mut interned.message_id, id),
            share(&mut interned.request, request),
        )),
        _ => None,
    };
    let record = record(
        dt,
        message.model.unwrap_or(""),
        usage.input_tokens.unwrap_or(0),
        usage.output_tokens.unwrap_or(0),
        usage.cache_creation_input_tokens.unwrap_or(0),
        usage.cache_read_input_tokens.unwrap_or(0),
        share(&mut interned.session, parsed.session_id.unwrap_or("?")),
        project,
    );
    Some(CachedRecord { key, record })
}

/// The original read: parse the whole line into a `serde_json::Value` and
/// pick the fields out of it. Slow, and only reached by lines the typed parse
/// rejects — but it is the definition of what a line means, so its result is
/// what the typed path has to reproduce.
fn reference_line(line: &[u8], project: &Arc<str>, interned: &mut Interned) -> Option<CachedRecord> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
        return None;
    };
    let msg = &v["message"];
    let usage = &msg["usage"];
    if usage.is_null() {
        return None;
    }
    let Some(ts) = v["timestamp"].as_str() else {
        return None;
    };
    let Ok(dt) = DateTime::parse_from_rfc3339(ts) else {
        return None;
    };
    let key = match (msg["id"].as_str(), v["requestId"].as_str()) {
        (Some(id), Some(request)) => Some((
            share(&mut interned.message_id, id),
            share(&mut interned.request, request),
        )),
        _ => None,
    };
    let record = record(
        dt.with_timezone(&Utc),
        msg["model"].as_str().unwrap_or(""),
        usage["input_tokens"].as_u64().unwrap_or(0),
        usage["output_tokens"].as_u64().unwrap_or(0),
        usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
        usage["cache_read_input_tokens"].as_u64().unwrap_or(0),
        share(&mut interned.session, v["sessionId"].as_str().unwrap_or("?")),
        project,
    );
    Some(CachedRecord { key, record })
}

/// Token total and list-price cost for one assistant message.
fn record(
    dt: DateTime<Utc>,
    model: &str,
    tin: u64,
    tout: u64,
    tcw: u64,
    tcr: u64,
    session_id: Arc<str>,
    project: &Arc<str>,
) -> Record {
    let family = family_of(model);
    let p = price(family);
    let cost = (tin as f64 * p.input
        + tout as f64 * p.output
        + tcw as f64 * p.cache_write
        + tcr as f64 * p.cache_read)
        / 1e6;
    Record {
        dt,
        tokens: tin + tout + tcw + tcr,
        cost,
        is_opus: family == "opus",
        family,
        session_id,
        project: project.clone(),
    }
}

/// The last string seen in each of a line's id fields. Consecutive lines
/// repeat them — the session id on every line of a file — so each is shared
/// with the next line instead of allocated again.
#[derive(Default)]
struct Interned {
    session: Arc<str>,
    message_id: Arc<str>,
    request: Arc<str>,
}

fn share(slot: &mut Arc<str>, value: &str) -> Arc<str> {
    if &**slot != value {
        *slot = Arc::from(value);
    }
    slot.clone()
}

/// A session log's project: the directory Claude Code filed it under.
fn project_name(path: &Path) -> Arc<str> {
    Arc::from(
        path.parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy())
            .unwrap_or_default(),
    )
}

fn find_jsonl(root: &Path) -> Vec<PathBuf> {
    let pattern = format!("{}/**/*.jsonl", root.to_string_lossy());
    match glob::glob(&pattern) {
        Ok(paths) => paths.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // ── helpers ──

    /// A small deterministic generator, so these tests need no extra dev
    /// dependency and always build the same corpus.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// A realistic assistant line with usage, in a random key order.
    fn usage_json(rng: &mut Rng, session: &str, msg: &str, request: &str, ts: &str) -> String {
        let (tin, tout, tcw, tcr) =
            (rng.below(200_000), rng.below(50_000), rng.below(5_000), rng.below(1_000_000));
        let model = ["claude-opus-4-7", "claude-sonnet-4-5", "claude-haiku-4-5"]
            [rng.below(3) as usize];
        let mut fields = vec![
            format!(r#""timestamp":"{ts}""#),
            format!(r#""sessionId":"{session}""#),
            format!(r#""requestId":"{request}""#),
            format!(
                r#""message":{{"id":"{msg}","model":"{model}","role":"assistant","usage":{{"input_tokens":{tin},"output_tokens":{tout},"cache_creation_input_tokens":{tcw},"cache_read_input_tokens":{tcr}}},"content":[{{"type":"text","text":"{}"}}]}}"#,
                "x".repeat(rng.below(40) as usize)
            ),
        ];
        // Sometimes another key named `usage` elsewhere on the line, to keep
        // the pre-filter honest.
        if rng.below(4) == 0 {
            fields.push(r#""toolUseResult":{"usage":{"input_tokens":9}}"#.to_string());
        }
        for i in (1..fields.len()).rev() {
            let j = rng.below(i as u64 + 1) as usize;
            fields.swap(i, j);
        }
        let pad = if rng.below(2) == 0 { " " } else { "" };
        format!("{{{}{}}}", fields.join(","), pad)
    }

    /// A line with no `usage` key — most of a log's bytes.
    fn filler_json(rng: &mut Rng) -> String {
        let text: String = (0..rng.below(300))
            .map(|_| (b'a' + rng.below(26) as u8) as char)
            .collect();
        format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"tool_result","content":{{"output":"the word usage appears here: {text}"}}}}]}}}}"#
        )
    }

    fn write(path: &Path, lines: &[String]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(path).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    fn append(path: &Path, text: &str) {
        let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    /// The scanner's original Claude read, verbatim: whole file as a `String`,
    /// one `serde_json::Value` per usage-bearing line. An independent oracle
    /// for everything above.
    fn legacy_records(root: &Path) -> Vec<CachedRecord> {
        let mut records = Vec::new();
        for fp in find_jsonl(root) {
            let project = project_name(&fp);
            let Ok(content) = std::fs::read_to_string(&fp) else { continue };
            for line in content.lines() {
                if !line.contains("\"usage\"") {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
                let msg = &v["message"];
                let usage = &msg["usage"];
                if usage.is_null() {
                    continue;
                }
                let Some(ts) = v["timestamp"].as_str() else { continue };
                let Ok(dt) = DateTime::parse_from_rfc3339(ts) else { continue };
                let key = match (msg["id"].as_str(), v["requestId"].as_str()) {
                    (Some(id), Some(req)) => Some((Arc::from(id), Arc::from(req))),
                    _ => None,
                };
                let model = msg["model"].as_str().unwrap_or("");
                let family = family_of(model);
                let tin = usage["input_tokens"].as_u64().unwrap_or(0);
                let tout = usage["output_tokens"].as_u64().unwrap_or(0);
                let tcw = usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                let tcr = usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
                let p = price(family);
                let cost = (tin as f64 * p.input
                    + tout as f64 * p.output
                    + tcw as f64 * p.cache_write
                    + tcr as f64 * p.cache_read)
                    / 1e6;
                records.push(CachedRecord {
                    key,
                    record: Record {
                        dt: dt.with_timezone(&Utc),
                        tokens: tin + tout + tcw + tcr,
                        cost,
                        is_opus: family == "opus",
                        family,
                        session_id: Arc::from(v["sessionId"].as_str().unwrap_or("?")),
                        project: project.clone(),
                    },
                });
            }
        }
        records
    }

    fn parse(line: &str) -> Option<CachedRecord> {
        parse_line(line.as_bytes(), &Arc::from("proj"), &mut Interned::default())
    }

    /// Read through `cache` and copy the records out, so a test can compare
    /// reads and then go on to look at the cache itself.
    fn read_all(root: &Path, cache: &mut ClaudeCache) -> (Vec<CachedRecord>, usize) {
        let records = read_records(root, cache);
        (records.iter().cloned().collect(), records.found())
    }

    fn reference(line: &str) -> Option<CachedRecord> {
        reference_line(line.as_bytes(), &Arc::from("proj"), &mut Interned::default())
    }

    fn plain_line() -> String {
        r#"{"timestamp":"2026-06-17T19:00:00.000Z","sessionId":"s1","requestId":"req_1","message":{"id":"msg_1","model":"claude-opus-4-7","usage":{"input_tokens":100,"output_tokens":200,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#.to_string()
    }

    // ── the typed parse ──

    #[test]
    fn plain_lines_take_the_typed_path() {
        let line = plain_line();
        assert!(serde_json::from_slice::<UsageLine<'_>>(line.as_bytes()).is_ok());
        let got = parse(&line).expect("a record");
        assert_eq!(got.key, Some((Arc::from("msg_1"), Arc::from("req_1"))));
        assert_eq!(got.record.tokens, 300);
        assert_eq!(got.record.family, "opus");
        assert_eq!(got.record.session_id.as_ref(), "s1");
    }

    #[test]
    fn typed_path_agrees_with_the_reference_on_every_awkward_line() {
        let base = plain_line();
        // Valid JSON in the plain shape: the typed parse has to take these.
        let plain: Vec<&str> = vec![
            base.as_str(),
            // Key order and whitespace are free.
            r#"{"message": {"usage": {"input_tokens": 1, "output_tokens": 2, "cache_creation_input_tokens": 3, "cache_read_input_tokens": 4}, "model": "claude-sonnet-4-5", "id": "m"}, "requestId": "r", "sessionId": "s", "timestamp": "2026-06-17T19:00:00Z" }"#,
            // Missing counts read as zero; an empty object still counts.
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","model":"claude-sonnet-4-5","usage":{"input_tokens":7}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","model":"claude-sonnet-4-5","usage":{}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","model":"claude-sonnet-4-5","usage":{"input_tokens":null,"output_tokens":5}}}"#,
            // Nothing to dedupe on unless both ids are there.
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","requestId":"r","message":{"usage":{"input_tokens":1}}}"#,
            // No model, or no session: the old defaults.
            r#"{"timestamp":"2026-06-17T19:00:00Z","message":{"id":"m","model":"claude-haiku-4-5","usage":{"input_tokens":1}}}"#,
            // A nested `timestamp` before the real one must not win.
            r#"{"message":{"timestamp":"2000-01-01T00:00:00Z","id":"m","usage":{"input_tokens":1}},"timestamp":"2026-06-17T19:00:00Z"}"#,
            // Text content that merely mentions usage, with escapes and unicode.
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","model":"x","usage":{"input_tokens":1},"content":[{"type":"text","text":"\"usage\" héllo → \u00e9 \n"}]}}"#,
            // Another `usage` key elsewhere, none under `message`: nothing to count.
            r#"{"timestamp":"2026-06-17T19:00:00Z","toolUseResult":{"usage":{"input_tokens":9}},"message":{"id":"m"}}"#,
            // Deserializes, but carries nothing countable.
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":null}}"#,
            r#"{"timestamp":"recent","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#,
            r#"{"sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#,
        ];
        // Valid JSON that strays from the shape. The typed parse rejects it
        // and the reference path has to produce the answer on its own.
        let strained: Vec<&str> = vec![
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":5}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1.0}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":-3}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":"7"}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":18446744073709551616}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","timestamp":"2026-06-18T00:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","requestId":"r","sessionId":"s","message":{"id":"msg\u005f1","usage":{"input_tokens":1}}}"#,
            r#"{"timestamp":123,"sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":"x"}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":[{"id":"m"}]}"#,
            r#"["timestamp"]"#,
            "null",
        ];
        // Not JSON at all.
        let broken: Vec<&str> = vec![
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}} trailing"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":trailing}"#,
            r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1,}}}"#,
            "",
            "   ",
            "{} {",
        ];

        // Each fixture has to be what its group says it is, so a typo in one
        // fails here instead of as a puzzling mismatch further down.
        for line in &plain {
            assert!(serde_json::from_slice::<serde_json::Value>(line.as_bytes()).is_ok(), "not JSON: {line:?}");
            assert!(serde_json::from_slice::<UsageLine<'_>>(line.as_bytes()).is_ok(), "not the plain shape: {line:?}");
        }
        for line in strained.iter().chain(broken.iter()) {
            assert!(serde_json::from_slice::<UsageLine<'_>>(line.as_bytes()).is_err(), "took the typed path: {line:?}");
        }
        for line in &strained {
            assert!(serde_json::from_slice::<serde_json::Value>(line.as_bytes()).is_ok(), "not JSON: {line:?}");
        }
        for line in &broken {
            assert!(serde_json::from_slice::<serde_json::Value>(line.as_bytes()).is_err(), "is JSON after all: {line:?}");
        }
        assert!(plain.len() > 10, "the fast path must actually be exercised");

        // Whichever path a line takes, the record is the same.
        for line in plain.iter().chain(strained.iter()).chain(broken.iter()) {
            assert_eq!(parse(line), reference(line), "{line:?}");
        }
        // And the reference path's answers are the scanner's long-standing ones.
        let count_is_zero = parse(r#"{"timestamp":"2026-06-17T19:00:00Z","sessionId":"s","message":{"id":"m","usage":5}}"#).unwrap();
        assert_eq!(count_is_zero.record.tokens, 0);
        let last_wins = parse(r#"{"timestamp":"2026-06-17T19:00:00Z","timestamp":"2026-06-18T00:00:00Z","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#).unwrap();
        assert_eq!(last_wins.record.dt.to_rfc3339(), "2026-06-18T00:00:00+00:00");
        let escaped = parse(r#"{"timestamp":"2026-06-17T19:00:00Z","requestId":"r","sessionId":"s","message":{"id":"msg\u005f1","usage":{"input_tokens":1}}}"#).unwrap();
        assert_eq!(escaped.key, Some((Arc::from("msg_1"), Arc::from("r"))));

        // A byte that isn't UTF-8 anywhere in the line: both paths reject it.
        let mut bytes = plain_line().into_bytes();
        bytes.splice(10..11, [0xFF]);
        let line = bytes.as_slice();
        assert_eq!(parse_line(line, &Arc::from("proj"), &mut Interned::default()), None);
        assert_eq!(reference_line(line, &Arc::from("proj"), &mut Interned::default()), None);

        // Nesting in a field nobody reads. Past serde_json's recursion limit
        // the reference path can't follow a line, so the typed path must not
        // count it either; on either side of that boundary both paths agree.
        let nested = |levels: usize, pad: String| {
            let mut line = r#"{"timestamp":"2026-06-17T19:00:00Z","pad":"#.to_string();
            line.push_str(&"[".repeat(levels));
            line.push('1');
            line.push_str(&"]".repeat(levels));
            line.push_str(&pad);
            line.push_str(r#","sessionId":"s","message":{"id":"m","usage":{"input_tokens":1}}}"#);
            line
        };
        assert!(parse(&nested(200, String::new())).is_none(), "too deep to count, as it always was");
        assert!(parse(&nested(40, String::new())).is_some());
        for levels in [0, 1, 60, 120, 124, 125, 126, 127, 128, 129, 200] {
            let line = nested(levels, String::new());
            assert_eq!(parse(&line), reference(&line), "{levels} levels");
        }

        // Brackets inside a string are text, however many and however deep.
        let in_text = nested(
            0,
            format!(r#","text":"{}","esc":"x\\\"{}""#, "[".repeat(300), "{".repeat(300)),
        );
        assert!(parse(&in_text).is_some());
        assert_eq!(parse(&in_text), reference(&in_text));

        // Wide rather than deep: the estimate overcounts and sends the line
        // down the reference path, which still counts it.
        let wide = nested(
            0,
            format!(
                r#","list":[{}]"#,
                (0..200).map(|i| format!(r#"{{"n":{i}}}"#)).collect::<Vec<_>>().join(",")
            ),
        );
        assert!(too_deep(wide.as_bytes()));
        assert!(parse(&wide).is_some());
        assert_eq!(parse(&wide), reference(&wide));
    }


    #[test]
    fn typed_path_agrees_with_the_reference_on_generated_lines() {
        let mut rng = Rng(0x5eed_1234);
        let mut typed = 0;
        for i in 0..3000 {
            let session = format!("sess-{:02}", rng.below(4));
            let msg = format!("msg_{:05}", rng.below(400));
            let request = format!("req_{:05}", rng.below(400));
            let line = if i % 5 == 0 {
                filler_json(&mut rng)
            } else {
                usage_json(&mut rng, &session, &msg, &request, "2026-06-17T19:00:00.000Z")
            };
            let got = parse(&line);
            assert_eq!(got, reference(&line), "line {i}: {line}");
            if serde_json::from_slice::<UsageLine<'_>>(line.as_bytes()).is_ok() {
                typed += 1;
            }
        }
        assert!(typed > 2000, "most generated usage lines should take the typed path");
    }

    // ── the cache ──

    /// Build a small tree of project dirs and session logs. Some messages
    /// repeat across files, as resumed sessions do, so order of reading
    /// matters to the result.
    fn corpus(root: &Path) {
        let mut rng = Rng(0xabc_def);
        for p in 0..4 {
            for f in 0..3 {
                let session = format!("sess-{p}{f}");
                let mut lines = Vec::new();
                for i in 0..(5 + rng.below(6)) as u64 {
                    // Every fourth message also shows up in another project.
                    let (msg, request) = if i % 4 == 0 {
                        (format!("msg_shared_{:03}", i), format!("req_shared_{:03}", i))
                    } else {
                        (format!("msg_{p}{f}{:03}", i), format!("req_{p}{f}{:03}", i))
                    };
                    let ts = format!("2026-06-{:02}T{:02}:00:00.000Z", 10 + i % 8, p * 3 + f);
                    if rng.below(3) == 0 {
                        lines.push(filler_json(&mut rng));
                    }
                    lines.push(usage_json(&mut rng, &session, &msg, &request, &ts));
                }
                write(
                    &root.join(format!("proj-{p}")).join(format!("{session}.jsonl")),
                    &lines,
                );
            }
        }
    }

    #[test]
    fn cached_reads_match_full_reads_across_every_kind_of_change() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        corpus(&root);
        let first = root.join("proj-0").join("sess-00.jsonl");
        let second = root.join("proj-1").join("sess-11.jsonl");
        let mut cache = ClaudeCache::default();

        // After every change: the cached read, a cold read and the original
        // algorithm must all say the same thing.
        fn check(root: &Path, cache: &mut ClaudeCache, step: &str) {
            let (cached, files) = read_all(root, cache);
            let (cold, cold_files) = read_all(root, &mut ClaudeCache::default());
            assert_eq!(files, cold_files, "{step}");
            assert_eq!(cached, cold, "cached vs cold: {step}");
            assert_eq!(cold, legacy_records(root), "cold vs original algorithm: {step}");
            assert!(!cold.is_empty(), "{step}");
        }

        check(&root, &mut cache, "first read");
        check(&root, &mut cache, "nothing changed");
        assert_eq!(cache.files.len(), 12);

        let line = usage_json(
            &mut Rng(7),
            "sess-00",
            "msg_new_1",
            "req_new_1",
            "2026-06-25T09:00:00.000Z",
        );
        append(&first, &format!("{line}\n"));
        check(&root, &mut cache, "appended a line");

        // A line mid-write has no `\n` yet. It must not be consumed until it
        // is finished.
        let partial = usage_json(
            &mut Rng(8),
            "sess-00",
            "msg_new_2",
            "req_new_2",
            "2026-06-25T09:05:00.000Z",
        );
        let (cut, rest) = partial.split_at(partial.len() - 20);
        let cut_len = cut.len() as u64;
        append(&first, cut);
        check(&root, &mut cache, "half of a line");
        // Reading stops at the last finished line; the unfinished bytes wait.
        assert_eq!(
            cache.files[&first].consumed,
            std::fs::metadata(&first).unwrap().len() - cut_len
        );
        append(&first, &format!("{rest}\n"));
        check(&root, &mut cache, "line finished");
        assert_eq!(cache.files[&first].consumed, std::fs::metadata(&first).unwrap().len());

        append(&second, "…no newline at all");
        check(&root, &mut cache, "unfinished tail that never completes");
        append(&second, "\r\n");
        check(&root, &mut cache, "finished with CRLF");

        // Several files at once, one of them brand new.
        append(&second, &format!("{}\n", usage_json(&mut Rng(9), "sess-11", "m9", "r9", "2026-06-25T10:00:00Z")));
        let fresh = root.join("proj-3").join("sess-33").join("new.jsonl");
        write(&fresh, &[usage_json(&mut Rng(10), "sess-33", "m10", "r10", "2026-06-25T11:00:00Z")]);
        append(&fresh, "\n");
        check(&root, &mut cache, "several files changed");

        // Shrinking: the cached prefix is no longer all there.
        let len = std::fs::metadata(&first).unwrap().len();
        let file = std::fs::OpenOptions::new().write(true).open(&first).unwrap();
        file.set_len(len / 2).unwrap();
        drop(file);
        check(&root, &mut cache, "truncated");

        // Rewritten under the same name: it opens with the same line, so the
        // head fingerprint matches, and it's longer than the cached prefix,
        // so it looks like a plain append — but the bytes just before where
        // the last read stopped are different. Only the seam can tell.
        let stopped = cache.files[&first].consumed;
        let old_head = cache.files[&first].head.clone();
        let old_seam = cache.files[&first].seam.clone();
        let first_line = {
            let text = std::fs::read_to_string(&first).unwrap();
            text[..text.find('\n').unwrap() + 1].to_string()
        };
        let rewritten = format!(
            "{first_line}{}{}\n",
            "~".repeat(8192),
            usage_json(&mut Rng(11), "sess-00", "m11", "r11", "2026-06-26T00:00:00Z")
        );
        let bytes = rewritten.as_bytes();
        assert!(stopped > first_line.len() as u64 + old_seam.len() as u64);
        assert!(bytes.len() as u64 > stopped, "longer than the cached prefix");
        assert_eq!(&bytes[..old_head.len()], &old_head[..], "same head");
        assert_ne!(
            &bytes[stopped as usize - old_seam.len()..stopped as usize],
            &old_seam[..],
            "different seam"
        );
        std::fs::write(&first, &rewritten).unwrap();
        check(&root, &mut cache, "rewritten in place with the same head");
        assert_eq!(cache.files[&first].consumed, rewritten.len() as u64);

        std::fs::remove_file(&fresh).unwrap();
        check(&root, &mut cache, "a file went away");
        assert_eq!(cache.files.len(), 12);
        assert!(!cache.files.contains_key(&fresh));

        // An empty file, then one line, then another.
        let empty = root.join("proj-2").join("empty.jsonl");
        write(&empty, &[]);
        check(&root, &mut cache, "empty file");
        append(&empty, "not json\n");
        check(&root, &mut cache, "one junk line");
        append(&empty, &format!("{}\n", usage_json(&mut Rng(12), "e", "m12", "r12", "2026-06-26T01:00:00Z")));
        check(&root, &mut cache, "a real line after junk");
    }

    #[test]
    fn unchanged_files_are_not_read_again() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        corpus(&root);
        let mut cache = ClaudeCache::default();
        read_records(&root, &mut cache);

        let rest = plan(&root, &mut cache);
        assert!(rest.jobs.is_empty(), "nothing changed, nothing to read");
        assert_eq!(rest.unread, 0);
        assert!(rest.slots.iter().all(|s| s.is_some()));
        assert_eq!(rest.files.len(), 12);
    }

    #[test]
    fn a_grown_file_is_read_from_where_its_last_read_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let log = root.join("proj").join("s.jsonl");
        write(&log, &[plain_line(), plain_line()]);
        let mut cache = ClaudeCache::default();
        read_records(&root, &mut cache);
        let stopped = cache.files[&log].consumed;

        let more = format!("{}\n", usage_json(&mut Rng(1), "s", "m", "r", "2026-06-18T00:00:00Z"));
        append(&log, &more);
        let next = plan(&root, &mut cache);
        assert_eq!(next.jobs.len(), 1);
        assert_eq!(next.jobs[0].cost(), more.len() as u64, "only the new bytes");
        assert_eq!(next.jobs[0].prev.as_ref().unwrap().consumed, stopped);
    }

    #[test]
    fn a_file_that_shrank_is_read_from_the_start() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let log = root.join("proj").join("s.jsonl");
        write(&log, &[plain_line(), plain_line(), plain_line()]);
        let mut cache = ClaudeCache::default();
        read_records(&root, &mut cache);

        std::fs::write(&log, plain_line()).unwrap();
        let len = std::fs::metadata(&log).unwrap().len();
        let next = plan(&root, &mut cache);
        assert_eq!(next.jobs.len(), 1);
        assert_eq!(next.jobs[0].cost(), len, "a shrink can't be continued");
    }

    #[test]
    fn a_last_line_without_a_newline_is_counted_but_not_held_final() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let log = root.join("p").join("s.jsonl");
        // A final line needs no `\n` — `str::lines`, which this replaced,
        // always read it, and so does the byte reader.
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(
            &log,
            format!(
                "{}\n{}",
                plain_line(),
                usage_json(&mut Rng(3), "s", "m", "r", "2026-06-18T00:00:00Z")
            ),
        )
        .unwrap();
        let mut cache = ClaudeCache::default();
        let (records, _) = read_all(&root, &mut cache);
        assert_eq!(records.len(), 2);
        assert_eq!(records, legacy_records(&root));
        // Nothing says the writer has finished with it, so it isn't held as
        // read…
        assert_eq!(cache.files[&log].consumed, plain_line().len() as u64 + 1);
        // …and is looked at again next time, with the same answer.
        let (again, _) = read_all(&root, &mut cache);
        assert_eq!(again, records);
    }

    #[test]
    fn one_bad_byte_costs_its_line_not_its_file() {
        // The read this replaced called `read_to_string`, which fails on a
        // whole file that holds a byte which isn't UTF-8 — so every session
        // in it vanished from the totals whenever a scan caught a log
        // mid-write of a multi-byte character. This reader works in bytes
        // and only the line the byte sits in is lost. That is a deliberate
        // difference from the original read, not an oversight.
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let log = root.join("proj").join("s.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let mut bytes = plain_line().into_bytes();
        bytes.push(b'\n');
        let mut damaged =
            usage_json(&mut Rng(21), "s1", "m-damaged", "r-damaged", "2026-06-18T00:00:00Z")
                .into_bytes();
        damaged.insert(damaged.len() - 1, 0xFF);
        bytes.extend_from_slice(&damaged);
        bytes.push(b'\n');
        bytes.extend_from_slice(
            usage_json(&mut Rng(22), "s1", "m-sound", "r-sound", "2026-06-18T01:00:00Z").as_bytes(),
        );
        bytes.push(b'\n');
        std::fs::write(&log, bytes).unwrap();

        let mut cache = ClaudeCache::default();
        let (records, files) = read_all(&root, &mut cache);
        assert_eq!(files, 1);
        let kept: Vec<(String, String)> = records
            .iter()
            .filter_map(|r| r.key.clone())
            .map(|k| (k.0.to_string(), k.1.to_string()))
            .collect();
        assert_eq!(
            kept,
            [
                ("msg_1".to_string(), "req_1".to_string()),
                ("m-sound".to_string(), "r-sound".to_string()),
            ],
            "the two sound lines count; the damaged one is the only loss"
        );
        // For contrast: the original read lost all three.
        assert!(legacy_records(&root).is_empty());
        // And a repeat read through the cache says the same.
        let (again, _) = read_all(&root, &mut cache);
        assert_eq!(again, records);
    }

    #[test]
    fn reading_on_several_threads_reads_the_same_records() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        corpus(&root);
        let mut rng = Rng(99);
        for i in 0..9 {
            let mut lines = Vec::new();
            for _ in 0..400 {
                lines.push(filler_json(&mut rng));
            }
            lines.push(usage_json(
                &mut rng,
                &format!("big-{i}"),
                &format!("bm{i}"),
                &format!("br{i}"),
                "2026-06-20T00:00:00Z",
            ));
            write(&root.join("big").join(format!("{i}.jsonl")), &lines);
        }

        let (serial, files) = read_all(&root, &mut ClaudeCache::default());
        assert_eq!(files, 21);

        let next = plan(&root, &mut ClaudeCache::default());
        let mut slots = next.slots;
        for (index, file) in read_with(next.jobs, 5) {
            slots[index] = file;
        }
        let mut spread: Vec<CachedRecord> = Vec::new();
        for mut slot in slots.into_iter().flatten() {
            spread.append(&mut slot.records);
            spread.append(&mut slot.tail);
        }
        assert_eq!(spread, serial);
        assert_eq!(spread, legacy_records(&root));
    }

    #[test]
    fn a_first_read_big_enough_to_split_takes_the_threaded_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let mut rng = Rng(5);
        let filler = "x".repeat(64 * 1024);
        for i in 0..5 {
            let mut lines = Vec::new();
            for _ in 0..30 {
                lines.push(format!(r#"{{"type":"user","pad":"{filler}"}}"#));
            }
            lines.push(usage_json(
                &mut rng,
                &format!("s{i}"),
                &format!("m{i}"),
                &format!("r{i}"),
                "2026-06-20T00:00:00Z",
            ));
            write(&root.join("p").join(format!("{i}.jsonl")), &lines);
        }
        let total: u64 = std::fs::read_dir(root.join("p"))
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert!(total > MIN_BYTES_PER_WORKER, "{total} bytes");
        assert!(worker_count_of(total, 5) >= 2);

        let (records, files) = read_all(&root, &mut ClaudeCache::default());
        assert_eq!(files, 5);
        assert_eq!(records, legacy_records(&root));
    }

    #[test]
    fn worker_count_stays_modest() {
        assert_eq!(worker_count_of(0, 0), 0);
        assert_eq!(worker_count_of(MIN_BYTES_PER_WORKER - 1, 100), 1);
        assert_eq!(worker_count_of(u64::MAX, 3), 3);
        let many = worker_count_of(u64::MAX, 1000);
        assert!(many >= 2 && many <= MAX_WORKERS);
    }

    #[test]
    fn an_unreadable_file_contributes_nothing_and_drops_out_of_the_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("claude");
        let junk = root.join("p").join("b.jsonl");
        write(&root.join("p").join("a.jsonl"), &[plain_line()]);
        write(&junk, &["{not json".to_string()]);
        let mut cache = ClaudeCache::default();
        let (records, files) = read_all(&root, &mut cache);
        assert_eq!(files, 2);
        assert_eq!(records.len(), 1);

        std::fs::remove_file(&junk).unwrap();
        let (records, files) = read_all(&root, &mut cache);
        assert_eq!(files, 1);
        assert_eq!(records.len(), 1);
        assert_eq!(cache.files.len(), 1, "the removed file is forgotten");

        // Something that can't be opened as a file, if the glob lists it at
        // all, is skipped rather than failing the scan.
        std::fs::create_dir_all(root.join("p").join("c.jsonl")).unwrap();
        let (records, _) = read_all(&root, &mut cache);
        assert_eq!(records.len(), 1);
    }
}
