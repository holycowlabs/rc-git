//! Content search: which lines of a set of files hold a literal string.
//!
//! Nothing here walks a tree. The caller names the blobs or working-tree files to read, a
//! batch at a time, and each call stops once it has read `max_bytes`, so no call holds a pool
//! handle through a whole repository and the caller can stop between batches.

use std::num::NonZero;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use memchr::memmem::Finder;

use crate::blob::{RawRead, is_binary, line_starts, read_blob_raw_in};
use crate::error::Result;
use crate::oid::Oid;
use crate::repo::Repository;

/// Largest file a search reads: 1 MiB. A bigger one costs a header read or a `stat` and is
/// reported as [`FileSearch::TooLarge`].
pub const DEFAULT_SEARCH_FILE_LIMIT: u64 = 1024 * 1024;

/// Bytes one search call reads before it stops: 8 MiB. Each thread finishes the file it holds.
pub const DEFAULT_SEARCH_BATCH_BYTES: u64 = 8 * 1024 * 1024;

/// Matching lines kept per file; a file with more reports [`FileSearch::Searched`] `truncated`.
pub const MAX_LINES_PER_FILE: usize = 100;

/// Longest excerpt of a matching line, in bytes. A longer line is cut to a window that starts
/// a little before its first match.
pub const EXCERPT_BYTES: usize = 200;

/// Bytes of a long line kept before its first match in the excerpt.
const EXCERPT_LEAD_BYTES: usize = EXCERPT_BYTES / 4;

/// What to look for: a literal byte string, with smart case. A query with no ASCII uppercase
/// letter matches ASCII letters in either case; one with an uppercase letter matches exactly.
/// Letters outside ASCII always match exactly.
#[derive(Debug, Clone)]
pub struct ContentQuery {
    finder: Finder<'static>,
    ignore_case: bool,
}

impl ContentQuery {
    /// The query for `text`, or `None` when it is empty, which would match everywhere.
    #[must_use]
    pub fn new(text: &[u8]) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let ignore_case = !text.iter().any(u8::is_ascii_uppercase);
        Some(Self {
            finder: Finder::new(text).into_owned(),
            ignore_case,
        })
    }

    fn needle_len(&self) -> usize {
        self.finder.needle().len()
    }
}

/// Bounds for one search call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchLimits {
    /// Largest file read, clamped to [`crate::MAX_READ_LIMIT`]; a bigger one is
    /// [`FileSearch::TooLarge`].
    pub file_limit: u64,
    /// Bytes read before the call stops; each thread finishes the file it holds.
    pub max_bytes: u64,
}

impl Default for SearchLimits {
    fn default() -> Self {
        Self {
            file_limit: DEFAULT_SEARCH_FILE_LIMIT,
            max_bytes: DEFAULT_SEARCH_BATCH_BYTES,
        }
    }
}

/// One line that holds the query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    /// Zero-based line number, counted as [`crate::BlobContent::Text`] counts lines.
    pub line: usize,
    /// Byte offset of the first match from the start of the line.
    pub column: usize,
    /// The line, or a window of it when it is longer than [`EXCERPT_BYTES`], without its
    /// leading indentation or line ending. Cut only between UTF-8 characters.
    pub excerpt: Vec<u8>,
    /// Byte ranges of the matches inside `excerpt`, in order and not overlapping. A match the
    /// window cut is clipped to it; one outside it is left out.
    pub ranges: Vec<Range<usize>>,
}

/// What searching one file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSearch {
    /// Text that was searched; `lines` is empty when nothing matched.
    Searched {
        /// Matching lines in file order, at most [`MAX_LINES_PER_FILE`].
        lines: Vec<LineMatch>,
        /// Whether more lines matched than `lines` holds.
        truncated: bool,
    },
    /// A NUL byte near the start; not searched.
    Binary,
    /// Larger than the limit; not read.
    TooLarge {
        /// Size in bytes.
        size: u64,
        /// The limit that was exceeded.
        limit: u64,
    },
    /// A working-tree file that could not be read, such as one deleted since it was listed.
    Unreadable {
        /// Which read failed and why.
        error: String,
    },
}

/// One search call's results: one entry per file it reached, in the order asked. Fewer
/// entries than files asked for means the call stopped at `max_bytes`; ask again for the rest.
pub type SearchBatch = Vec<FileSearch>;

impl Repository {
    /// Searches the blobs `oids` until about `limits.max_bytes` have been read, on up to
    /// [`MAX_SEARCH_THREADS`] threads, each with its own handle. Each blob's size comes
    /// from its header first, so one over `limits.file_limit` is never decoded. Results come
    /// back in the order asked. A blob listed twice is searched twice; dedupe before calling.
    ///
    /// # Errors
    /// [`crate::Error::Object`] when a blob is missing, [`crate::Error::WrongKind`] when an
    /// id is not a blob: the first such blob in the order asked.
    pub fn search_blobs(
        &self,
        oids: &[Oid],
        query: &ContentQuery,
        limits: SearchLimits,
    ) -> Result<SearchBatch> {
        let claims = Claims::new(oids.len(), limits.max_bytes);
        claims.run_parallel(|| {
            self.with(|repo| {
                claims.drain(query, |index| {
                    read_blob_raw_in(repo, oids[index], limits.file_limit).map(Ok)
                });
            });
        });
        claims.into_batch()
    }

    /// Searches the working-tree files at the repository-relative `paths` until about
    /// `limits.max_bytes` have been read, on up to [`MAX_SEARCH_THREADS`] threads. Each size
    /// comes from a `stat` first, as in [`Repository::worktree_file`]. Results come back in
    /// the order asked. A file that cannot be read is reported as [`FileSearch::Unreadable`]
    /// and does not stop the search.
    ///
    /// # Errors
    /// [`crate::Error::Worktree`] for a bare repository.
    pub fn search_worktree_files(
        &self,
        paths: &[impl AsRef<str> + Sync],
        query: &ContentQuery,
        limits: SearchLimits,
    ) -> Result<SearchBatch> {
        self.require_work_dir("search working tree files", "")?;
        let claims = Claims::new(paths.len(), limits.max_bytes);
        claims.run_parallel(|| {
            claims.drain(query, |index| {
                let read = self.worktree_file_raw(paths[index].as_ref(), limits.file_limit);
                Ok(read.map_err(|err| FileSearch::Unreadable {
                    error: err.to_string(),
                }))
            });
        });
        claims.into_batch()
    }
}

/// Most threads one search call runs, fewer on a machine with fewer cores. Workers past the
/// repository's handle pool read through a temporary handle dropped when the call returns.
pub const MAX_SEARCH_THREADS: usize = 8;

/// The files of one search call, handed out in order to whichever worker asks next. Every
/// index handed out is finished before the call returns, so the results always form an
/// unbroken prefix of the files asked for.
struct Claims {
    next: AtomicUsize,
    read: AtomicU64,
    max_bytes: u64,
    failed: AtomicBool,
    slots: Vec<OnceLock<Result<FileSearch>>>,
}

impl Claims {
    fn new(len: usize, max_bytes: u64) -> Self {
        Self {
            next: AtomicUsize::new(0),
            read: AtomicU64::new(0),
            max_bytes,
            failed: AtomicBool::new(false),
            slots: (0..len).map(|_| OnceLock::new()).collect(),
        }
    }

    /// Runs `worker` on one thread per file, up to the core count and [`MAX_SEARCH_THREADS`].
    fn run_parallel(&self, worker: impl Fn() + Sync) {
        let cores = std::thread::available_parallelism().map_or(1, NonZero::get);
        let threads = self.slots.len().min(cores).min(MAX_SEARCH_THREADS);
        if threads <= 1 {
            worker();
            return;
        }
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(&worker);
            }
        });
    }

    /// The next file to search, or `None` once every file is handed out, the byte budget is
    /// spent, or a read failed.
    fn claim(&self) -> Option<usize> {
        if self.failed.load(Ordering::Relaxed)
            || self.read.load(Ordering::Relaxed) >= self.max_bytes
        {
            return None;
        }
        let index = self.next.fetch_add(1, Ordering::Relaxed);
        (index < self.slots.len()).then_some(index)
    }

    /// Claims files until none are left, reading each with `read` and searching it. `read`
    /// answers an error that ends the call, or a file's own outcome when it could not be read.
    fn drain(
        &self,
        query: &ContentQuery,
        mut read: impl FnMut(usize) -> Result<std::result::Result<RawRead, FileSearch>>,
    ) {
        let mut folded = Vec::new();
        while let Some(index) = self.claim() {
            let found = read(index).map(|outcome| match outcome {
                Ok(raw) => {
                    self.read.fetch_add(bytes_read(&raw), Ordering::Relaxed);
                    search_raw(&raw, query, &mut folded)
                }
                Err(unread) => unread,
            });
            if found.is_err() {
                self.failed.store(true, Ordering::Relaxed);
            }
            // Each index is claimed once, so its slot is always empty here.
            let _ = self.slots[index].set(found);
        }
    }

    /// The finished files in order, or the first error among them.
    fn into_batch(self) -> Result<SearchBatch> {
        self.slots
            .into_iter()
            .map_while(OnceLock::into_inner)
            .collect()
    }
}

/// Bytes a read pulled into memory: nothing for a file over the limit.
fn bytes_read(raw: &RawRead) -> u64 {
    match raw {
        RawRead::Data(data) => u64::try_from(data.len()).unwrap_or(u64::MAX),
        RawRead::TooLarge { .. } => 0,
    }
}

/// What `raw` holds of the query. `folded` is scratch space, reused across files.
fn search_raw(raw: &RawRead, query: &ContentQuery, folded: &mut Vec<u8>) -> FileSearch {
    match raw {
        RawRead::Data(data) if is_binary(data) => FileSearch::Binary,
        RawRead::Data(data) => search_text(data, query, folded),
        RawRead::TooLarge { size, limit } => FileSearch::TooLarge {
            size: *size,
            limit: *limit,
        },
    }
}

/// Every line of `data` holding the query, up to [`MAX_LINES_PER_FILE`]. Folding ASCII case
/// into `folded` keeps every byte at its offset, so offsets into it are offsets into `data`.
/// The line index is built only once a match is found: most files searched hold none.
fn search_text(data: &[u8], query: &ContentQuery, folded: &mut Vec<u8>) -> FileSearch {
    let haystack = if query.ignore_case {
        folded.clear();
        folded.extend_from_slice(data);
        folded.make_ascii_lowercase();
        folded.as_slice()
    } else {
        data
    };
    let mut matches = query.finder.find_iter(haystack).peekable();
    if matches.peek().is_none() {
        return FileSearch::Searched {
            lines: Vec::new(),
            truncated: false,
        };
    }
    let line_starts = line_starts(data);
    let mut lines = Vec::new();
    let mut current: Option<(usize, Vec<usize>)> = None;
    for start in matches {
        let line = line_starts
            .partition_point(|&s| s <= start)
            .saturating_sub(1);
        if let Some((open, starts)) = &mut current
            && *open == line
        {
            starts.push(start);
            continue;
        }
        if let Some((open, starts)) = current.replace((line, vec![start])) {
            lines.push(line_match(data, &line_starts, open, &starts, query));
            if lines.len() == MAX_LINES_PER_FILE {
                return FileSearch::Searched {
                    lines,
                    truncated: true,
                };
            }
        }
    }
    if let Some((open, starts)) = current {
        lines.push(line_match(data, &line_starts, open, &starts, query));
    }
    FileSearch::Searched {
        lines,
        truncated: false,
    }
}

/// The match record for `line`, whose matches begin at the file offsets `starts`.
fn line_match(
    data: &[u8],
    line_starts: &[usize],
    line: usize,
    starts: &[usize],
    query: &ContentQuery,
) -> LineMatch {
    let begin = line_starts.get(line).copied().unwrap_or(0);
    let end = line_starts.get(line + 1).copied().unwrap_or(data.len());
    let mut text = &data[begin..end];
    text = text.strip_suffix(b"\n").unwrap_or(text);
    text = text.strip_suffix(b"\r").unwrap_or(text);
    let mut ranges = Vec::with_capacity(starts.len());
    for &start in starts {
        let from = start - begin;
        ranges.push(from..(from + query.needle_len()).min(text.len()));
    }
    let column = ranges.first().map_or(0, |range| range.start);
    let (excerpt, ranges) = excerpt(text, &ranges);
    LineMatch {
        line,
        column,
        excerpt,
        ranges,
    }
}

/// The part of `line` to show and the match ranges moved into it: the line without its
/// indentation, or, past [`EXCERPT_BYTES`], a window opening [`EXCERPT_LEAD_BYTES`] before
/// the first match.
fn excerpt(line: &[u8], ranges: &[Range<usize>]) -> (Vec<u8>, Vec<Range<usize>>) {
    let first = ranges.first().map_or(0, |range| range.start);
    let indent = line
        .iter()
        .take_while(|&&byte| byte == b' ' || byte == b'\t')
        .count();
    let mut start = indent.min(first);
    if line.len() - start > EXCERPT_BYTES {
        start = start.max(first.saturating_sub(EXCERPT_LEAD_BYTES));
        while start < first && is_continuation(line[start]) {
            start += 1;
        }
    }
    let mut end = line.len().min(start + EXCERPT_BYTES);
    while end > start && end < line.len() && is_continuation(line[end]) {
        end -= 1;
    }
    let mut moved = Vec::with_capacity(ranges.len());
    for range in ranges {
        if range.start < end && range.end > start {
            moved.push(range.start.max(start) - start..range.end.min(end) - start);
        }
    }
    (line[start..end].to_vec(), moved)
}

/// Whether `byte` continues a UTF-8 character, so a cut before it would split one.
fn is_continuation(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(data: &[u8], query: &str) -> FileSearch {
        let query = ContentQuery::new(query.as_bytes()).unwrap();
        search_raw(&RawRead::Data(data.to_vec()), &query, &mut Vec::new())
    }

    fn lines(found: FileSearch) -> Vec<LineMatch> {
        let FileSearch::Searched { lines, .. } = found else {
            panic!("expected a searched file, got {found:?}");
        };
        lines
    }

    #[test]
    fn an_empty_query_is_refused() {
        assert!(ContentQuery::new(b"").is_none());
    }

    #[test]
    fn lowercase_queries_ignore_ascii_case_and_uppercase_ones_do_not() {
        let data = b"Hello\nhello\nHELLO\n";
        let found: Vec<_> = lines(search(data, "hello"))
            .iter()
            .map(|m| m.line)
            .collect();
        assert_eq!(found, [0, 1, 2]);
        let found: Vec<_> = lines(search(data, "Hello"))
            .iter()
            .map(|m| m.line)
            .collect();
        assert_eq!(found, [0]);
        assert!(!ContentQuery::new(b"Hello").unwrap().ignore_case);
    }

    #[test]
    fn letters_outside_ascii_match_exactly() {
        assert!(lines(search("Đường\n".as_bytes(), "đường")).is_empty());
        assert_eq!(lines(search("Đường\n".as_bytes(), "Đường")).len(), 1);
    }

    #[test]
    fn every_match_on_a_line_is_one_record_with_a_range_each() {
        let found = lines(search(b"a\n  foo bar foo\nb\n", "foo"));
        assert_eq!(
            found,
            [LineMatch {
                line: 1,
                column: 2,
                excerpt: b"foo bar foo".to_vec(),
                ranges: vec![0..3, 8..11],
            }]
        );
    }

    #[test]
    fn the_line_ending_stays_out_of_the_excerpt() {
        let found = lines(search(b"x foo\r\ny\n", "foo"));
        assert_eq!(found[0].excerpt, b"x foo");
        let found = lines(search(b"last foo", "foo"));
        assert_eq!(found[0].excerpt, b"last foo");
    }

    #[test]
    fn a_long_line_is_cut_to_a_window_before_its_first_match() {
        let mut line = vec![b'x'; 500];
        line.extend_from_slice(b"needle");
        line.extend(vec![b'y'; 500]);
        let found = lines(search(&line, "needle"));
        let first = &found[0];
        assert_eq!(first.column, 500);
        assert_eq!(first.excerpt.len(), EXCERPT_BYTES);
        assert_eq!(first.ranges.len(), 1);
        assert_eq!(first.ranges[0], EXCERPT_LEAD_BYTES..EXCERPT_LEAD_BYTES + 6);
        assert_eq!(&first.excerpt[first.ranges[0].clone()], b"needle");
    }

    #[test]
    fn the_window_never_splits_a_character() {
        let mut line = "é".repeat(200).into_bytes();
        line.extend_from_slice(b"needle");
        line.extend("é".repeat(200).into_bytes());
        let found = lines(search(&line, "needle"));
        let excerpt = &found[0].excerpt;
        assert!(std::str::from_utf8(excerpt).is_ok(), "{excerpt:?}");
        assert!(excerpt.len() <= EXCERPT_BYTES);
        assert_eq!(&excerpt[found[0].ranges[0].clone()], b"needle");
    }

    #[test]
    fn a_match_the_window_leaves_out_is_dropped_from_the_ranges() {
        let mut line = b"needle".to_vec();
        line.extend(vec![b' '; 400]);
        line.extend_from_slice(b"needle");
        let found = lines(search(&line, "needle"));
        assert_eq!(
            found[0].ranges.len(),
            1,
            "the second match is past the window"
        );
        assert_eq!(found[0].ranges[0], 0..6);
    }

    #[test]
    fn lines_stop_at_the_cap_and_say_so() {
        let data = "hit\n".repeat(MAX_LINES_PER_FILE + 1);
        let FileSearch::Searched { lines, truncated } = search(data.as_bytes(), "hit") else {
            panic!("expected a searched file");
        };
        assert_eq!(lines.len(), MAX_LINES_PER_FILE);
        assert!(truncated);
        let data = "hit\n".repeat(MAX_LINES_PER_FILE);
        let FileSearch::Searched { lines, truncated } = search(data.as_bytes(), "hit") else {
            panic!("expected a searched file");
        };
        assert_eq!(lines.len(), MAX_LINES_PER_FILE);
        assert!(!truncated);
    }

    #[test]
    fn binary_and_oversized_content_is_not_searched() {
        assert_eq!(search(b"hit\0hit", "hit"), FileSearch::Binary);
        let query = ContentQuery::new(b"hit").unwrap();
        let too_large = RawRead::TooLarge { size: 9, limit: 4 };
        assert_eq!(
            search_raw(&too_large, &query, &mut Vec::new()),
            FileSearch::TooLarge { size: 9, limit: 4 }
        );
    }
}
