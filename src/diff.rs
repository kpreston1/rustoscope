//! Line diffs between the base and head text of a file, using `similar`.

use similar::{ChangeTag, TextDiff};

use crate::model::{DiffLine, DiffOp, Hunk};

/// Lines of unchanged context kept around each hunk (same as `git diff`).
pub const DEFAULT_CONTEXT: usize = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextDiffResult {
    pub hunks: Vec<Hunk>,
    pub additions: u32,
    pub deletions: u32,
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Diffs `old` against `new` line by line.
pub fn diff_text(old: &str, new: &str, context: usize) -> TextDiffResult {
    let diff = TextDiff::from_lines(old, new);
    let mut result = TextDiffResult::default();

    for group in diff.grouped_ops(context) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;

        let mut lines = Vec::new();
        for op in &group {
            for change in diff.iter_changes(op) {
                let op = match change.tag() {
                    ChangeTag::Equal => DiffOp::Context,
                    ChangeTag::Insert => {
                        result.additions += 1;
                        DiffOp::Add
                    }
                    ChangeTag::Delete => {
                        result.deletions += 1;
                        DiffOp::Remove
                    }
                };
                lines.push(DiffLine {
                    op,
                    old_line: change.old_index().map(|i| to_u32(i) + 1),
                    new_line: change.new_index().map(|i| to_u32(i) + 1),
                    text: change.value().trim_end_matches(['\n', '\r']).to_owned(),
                });
            }
        }

        result.hunks.push(Hunk {
            old_start: to_u32(old_range.start) + 1,
            old_lines: to_u32(old_range.len()),
            new_start: to_u32(new_range.start) + 1,
            new_lines: to_u32(new_range.len()),
            lines,
        });
    }
    result
}

/// Heuristic used by git: a NUL byte in the first 8000 bytes means binary.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_text_has_no_hunks() {
        let r = diff_text("a\nb\n", "a\nb\n", DEFAULT_CONTEXT);
        assert!(r.hunks.is_empty());
        assert_eq!((r.additions, r.deletions), (0, 0));
    }

    #[test]
    fn single_change_has_context_and_line_numbers() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n";
        let new = "1\n2\n3\n4\nfive\n6\n7\n8\n";
        let r = diff_text(old, new, 1);
        assert_eq!((r.additions, r.deletions), (1, 1));
        assert_eq!(r.hunks.len(), 1);
        let h = &r.hunks[0];
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (4, 3, 4, 3)
        );
        let ops: Vec<_> = h.lines.iter().map(|l| (l.op, l.text.as_str())).collect();
        assert_eq!(
            ops,
            [
                (DiffOp::Context, "4"),
                (DiffOp::Remove, "5"),
                (DiffOp::Add, "five"),
                (DiffOp::Context, "6"),
            ]
        );
        assert_eq!(h.lines[1].old_line, Some(5));
        assert_eq!(h.lines[1].new_line, None);
        assert_eq!(h.lines[2].new_line, Some(5));
    }

    #[test]
    fn distant_changes_make_separate_hunks() {
        let old: String = (1..=20).map(|i| format!("{i}\n")).collect();
        let new: String = (1..=20)
            .map(|i| match i {
                2 => "two\n".to_owned(),
                19 => "nineteen\n".to_owned(),
                _ => format!("{i}\n"),
            })
            .collect();
        let r = diff_text(&old, &new, DEFAULT_CONTEXT);
        assert_eq!(r.hunks.len(), 2);
        assert_eq!((r.additions, r.deletions), (2, 2));
    }

    #[test]
    fn added_file_counts_every_line() {
        let r = diff_text("", "a\nb\nc", DEFAULT_CONTEXT);
        assert_eq!((r.additions, r.deletions), (3, 0));
    }

    #[test]
    fn binary_detection() {
        assert!(is_binary(b"PNG\0\x01"));
        assert!(!is_binary(b"plain text"));
    }
}
