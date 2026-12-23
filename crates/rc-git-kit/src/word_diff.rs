//! Which words changed between a removed line and the added line that replaced it, so a diff
//! pane can mark them inside the line's band. Only the lines on screen are compared, and one
//! comparison is bounded in line length and in word pairs, so a minified file costs no more
//! than source code.

use std::ops::Range;

use rc_git_core::{DiffHunk, DiffLineKind};

/// The longest line compared, in bytes; past it nothing is marked.
const MAX_LINE_BYTES: usize = 2_000;
/// The most word pairs compared after the common start and end are cut; past it the whole
/// middle counts as changed.
const MAX_CELLS: usize = 10_000;

/// The changed byte ranges of a line pair, in order and apart from each other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedWords {
    /// Ranges of the removed line that the added line does not have.
    pub old: Vec<Range<usize>>,
    /// Ranges of the added line that the removed line did not have.
    pub new: Vec<Range<usize>>,
}

/// For each hunk and each of its lines, the index of the line it pairs with: the first removed
/// line of a change with the first added one after it, and so on, as side by side pairs them.
/// `None` for a context line and for the lines the longer side has left over.
#[must_use]
pub fn line_pairs(hunks: &[DiffHunk]) -> Vec<Vec<Option<usize>>> {
    hunks.iter().map(hunk_pairs).collect()
}

fn hunk_pairs(hunk: &DiffHunk) -> Vec<Option<usize>> {
    let mut pairs = vec![None; hunk.lines.len()];
    let mut removed = 0..0;
    let mut added = 0..0;
    for (index, line) in hunk.lines.iter().enumerate() {
        match line.kind {
            DiffLineKind::Context => {
                removed = 0..0;
                added = 0..0;
            }
            DiffLineKind::Removed => {
                if removed.is_empty() || !added.is_empty() {
                    removed = index..index;
                    added = 0..0;
                }
                removed.end = index + 1;
            }
            DiffLineKind::Added => {
                if added.is_empty() {
                    added = index..index;
                }
                let partner = removed.start + added.len();
                added.end = index + 1;
                if removed.contains(&partner)
                    && let Some(slot) = pairs.get_mut(partner)
                {
                    *slot = Some(index);
                    if let Some(slot) = pairs.get_mut(index) {
                        *slot = Some(partner);
                    }
                }
            }
        }
    }
    pairs
}

/// The words of `old` and `new` that differ. Nothing when the lines share less than half their
/// text, since a mark over most of a line says no more than its band, or when either is longer
/// than 2,000 bytes.
#[must_use]
pub fn changed_words(old: &str, new: &str) -> ChangedWords {
    if old == new || old.len() > MAX_LINE_BYTES || new.len() > MAX_LINE_BYTES {
        return ChangedWords::default();
    }
    let (old_words, new_words) = (words(old), words(new));
    let (old_kept, new_kept) = kept(old, &old_words, new, &new_words);
    let ink = |text: &str, words: &[Range<usize>], kept: &[bool], only_kept: bool| -> usize {
        words
            .iter()
            .zip(kept)
            .filter(|(_, kept)| !only_kept || **kept)
            .filter_map(|(word, _)| text.get(word.clone()))
            .filter(|word| !word.trim().is_empty())
            .map(str::len)
            .sum()
    };
    let shared = ink(old, &old_words, &old_kept, true) + ink(new, &new_words, &new_kept, true);
    let total = ink(old, &old_words, &old_kept, false) + ink(new, &new_words, &new_kept, false);
    if shared * 2 < total {
        return ChangedWords::default();
    }
    ChangedWords {
        old: changed_ranges(old, &old_words, &old_kept),
        new: changed_ranges(new, &new_words, &new_kept),
    }
}

/// `text` cut into runs of letters, digits and `_`, runs of whitespace, and single characters
/// of anything else.
fn words(text: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let mut words: Vec<Range<usize>> = Vec::new();
    let mut last = Class::Other;
    for (start, char) in text.char_indices() {
        let class = if char.is_alphanumeric() || char == '_' {
            Class::Word
        } else if char.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        };
        let end = start + char.len_utf8();
        match words.last_mut() {
            Some(word) if class == last && class != Class::Other => word.end = end,
            _ => words.push(start..end),
        }
        last = class;
    }
    words
}

/// Which words of each line belong to their longest common run of words.
fn kept(
    old: &str,
    old_words: &[Range<usize>],
    new: &str,
    new_words: &[Range<usize>],
) -> (Vec<bool>, Vec<bool>) {
    let old_text: Vec<&str> = old_words
        .iter()
        .filter_map(|w| old.get(w.clone()))
        .collect();
    let new_text: Vec<&str> = new_words
        .iter()
        .filter_map(|w| new.get(w.clone()))
        .collect();
    let same = |(a, b): &(&&str, &&str)| a == b;
    let head = old_text.iter().zip(&new_text).take_while(same).count();
    let shorter = old_text.len().min(new_text.len());
    let tail = old_text
        .iter()
        .rev()
        .zip(new_text.iter().rev())
        .take(shorter - head)
        .take_while(same)
        .count();
    let mut old_kept = vec![true; old_text.len()];
    let mut new_kept = vec![true; new_text.len()];
    let (old_middle, new_middle) = (head..old_text.len() - tail, head..new_text.len() - tail);
    old_kept[old_middle.clone()].fill(false);
    new_kept[new_middle.clone()].fill(false);
    if old_middle.len() * new_middle.len() <= MAX_CELLS {
        for (a, b) in common(&old_text[old_middle], &new_text[new_middle]) {
            old_kept[head + a] = true;
            new_kept[head + b] = true;
        }
    }
    (old_kept, new_kept)
}

/// The index pairs of a longest common subsequence of `old` and `new`.
fn common(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let width = new.len() + 1;
    let mut longest = vec![0u16; (old.len() + 1) * width];
    for a in (0..old.len()).rev() {
        for b in (0..new.len()).rev() {
            longest[a * width + b] = if old[a] == new[b] {
                longest[(a + 1) * width + b + 1] + 1
            } else {
                longest[(a + 1) * width + b].max(longest[a * width + b + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut a, mut b) = (0, 0);
    while a < old.len() && b < new.len() {
        if old[a] == new[b] {
            pairs.push((a, b));
            a += 1;
            b += 1;
        } else if longest[(a + 1) * width + b] >= longest[a * width + b + 1] {
            a += 1;
        } else {
            b += 1;
        }
    }
    pairs
}

/// The words not kept as byte ranges, joined across whitespace that alone parts two of them.
fn changed_ranges(text: &str, words: &[Range<usize>], kept: &[bool]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (word, _) in words.iter().zip(kept).filter(|(_, kept)| !**kept) {
        match ranges.last_mut() {
            Some(last)
                if text
                    .get(last.end..word.start)
                    .is_some_and(|gap| gap.trim().is_empty()) =>
            {
                last.end = word.end;
            }
            _ => ranges.push(word.clone()),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use rc_git_core::{DiffLine, LineEnd};

    use super::*;

    fn marked(old: &str, new: &str) -> (Vec<String>, Vec<String>) {
        let changed = changed_words(old, new);
        let cut = |text: &str, ranges: &[Range<usize>]| {
            ranges.iter().map(|r| text[r.clone()].to_owned()).collect()
        };
        (cut(old, &changed.old), cut(new, &changed.new))
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn only_the_words_that_differ_are_marked() {
        assert_eq!(
            marked(
                "let tint = color.opacity(0.1);",
                "let tint = color.opacity(TINT);"
            ),
            (strings(&["0.1"]), strings(&["TINT"]))
        );
        assert_eq!(
            marked(
                "fn draw(row: usize, wide: bool)",
                "fn paint(row: usize, tall: bool)"
            ),
            (strings(&["draw", "wide"]), strings(&["paint", "tall"]))
        );
    }

    #[test]
    fn words_only_one_line_has_mark_that_line_alone() {
        assert_eq!(
            marked("call(first)", "call(first, second)"),
            (strings(&[]), strings(&[", second"]))
        );
    }

    #[test]
    fn changed_words_next_to_each_other_are_one_mark() {
        assert_eq!(
            marked(
                "the quick brown fox jumps over",
                "the slow red fox jumps over"
            ),
            (strings(&["quick brown"]), strings(&["slow red"]))
        );
    }

    #[test]
    fn an_indent_change_marks_the_indent() {
        assert_eq!(
            marked("  return value;", "      return value;"),
            (strings(&["  "]), strings(&["      "]))
        );
    }

    #[test]
    fn lines_with_little_in_common_have_no_marks() {
        assert_eq!(
            changed_words("let total = sum(rows);", "return Err(Missing(path));"),
            ChangedWords::default()
        );
        assert_eq!(changed_words("same", "same"), ChangedWords::default());
        assert_eq!(changed_words("", "new text"), ChangedWords::default());
    }

    #[test]
    fn marks_fall_between_characters_of_any_width() {
        assert_eq!(
            marked(
                "say \u{201c}xin ch\u{e0}o\u{201d} now",
                "say \u{201c}xin c\u{1ea3}m\u{201d} now"
            ),
            (strings(&["ch\u{e0}o"]), strings(&["c\u{1ea3}m"]))
        );
    }

    #[test]
    fn a_line_over_the_limit_has_no_marks() {
        let long = "a ".repeat(MAX_LINE_BYTES / 2);
        assert_ne!(changed_words(&long, &long[2..]), ChangedWords::default());
        assert_eq!(
            changed_words(&format!("{long}b"), &long),
            ChangedWords::default()
        );
    }

    #[test]
    fn a_middle_over_the_cell_limit_is_marked_whole() {
        let line = |word: &str| format!("{} {} {}", "k".repeat(900), word.repeat(110), "end");
        let (old, new) = marked(&line("a,"), &line("b,"));
        assert_eq!((old.len(), new.len()), (1, 1), "one mark over the middle");
    }

    fn hunk(kinds: &str) -> DiffHunk {
        let lines = kinds
            .chars()
            .map(|kind| DiffLine {
                kind: match kind {
                    '-' => DiffLineKind::Removed,
                    '+' => DiffLineKind::Added,
                    _ => DiffLineKind::Context,
                },
                text: "x".into(),
                eol: LineEnd::Lf,
            })
            .collect();
        DiffHunk {
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            lines,
        }
    }

    #[test]
    fn removed_and_added_lines_pair_in_order_within_one_change() {
        assert_eq!(
            line_pairs(&[hunk(" --+ -++"), hunk("+-")]),
            [
                vec![None, Some(3), None, Some(1), None, Some(6), Some(5), None],
                vec![None, None],
            ]
        );
        assert_eq!(
            line_pairs(&[hunk("-+-+")]),
            [vec![Some(1), Some(0), Some(3), Some(2)]]
        );
    }
}
