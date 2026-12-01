use crate::model::{DiffHunk, DiffLine, DiffLineKind, FileDiff};

/// Diffs larger than this are cut off so the UI stays responsive.
pub(crate) const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;

/// Bytes inspected when guessing whether a file is binary (same heuristic as git).
const BINARY_SNIFF_BYTES: usize = 8000;

/// Parses `svn diff` output for one file.
pub(crate) fn parse_unified(path: &str, text: &str) -> FileDiff {
    let (text, truncated) = truncate_at_line(text, MAX_DIFF_BYTES);
    let mut diff = FileDiff { path: path.to_owned(), truncated, ..Default::default() };

    let mut in_props = false;
    // Lines still expected in the current hunk (old side, new side).
    let mut remaining = (0u32, 0u32);
    let mut next_line = (0u32, 0u32);

    for line in text.lines() {
        let in_hunk = remaining != (0, 0);

        if !in_hunk {
            // The marker follows the line it refers to, which may be the
            // hunk's last line, so it can arrive after the hunk's counts ran out.
            if line.starts_with('\\') {
                if let Some(hunk) = diff.hunks.last_mut() {
                    hunk.lines.push(DiffLine { kind: DiffLineKind::NoNewline, old_line: None, new_line: None, text: line.to_owned() });
                }
                continue;
            }
            if line.starts_with("Index: ") {
                in_props = false;
                continue;
            }
            if line.starts_with("Property changes on: ") {
                diff.has_property_changes = true;
                in_props = true;
                continue;
            }
            if in_props {
                continue;
            }
            if line.starts_with("Cannot display: file marked as a binary type") {
                diff.binary = true;
                continue;
            }
            if let Some((old, new)) = parse_hunk_header(line) {
                remaining = (old.1, new.1);
                next_line = (old.0, new.0);
                diff.hunks.push(DiffHunk { header: line.to_owned(), lines: Vec::new() });
            }
            // Anything else outside a hunk is a file header (`---`, `+++`, `===`).
            continue;
        }

        let hunk = diff.hunks.last_mut().expect("in a hunk");
        let (kind, rest) = match line.as_bytes().first() {
            Some(b'+') => (DiffLineKind::Added, &line[1..]),
            Some(b'-') => (DiffLineKind::Removed, &line[1..]),
            Some(b'\\') => (DiffLineKind::NoNewline, line),
            // svn writes empty context lines as a single space; tolerate a bare empty line too.
            Some(b' ') => (DiffLineKind::Context, &line[1..]),
            None => (DiffLineKind::Context, ""),
            _ => {
                remaining = (0, 0);
                continue;
            }
        };

        let (old_line, new_line) = match kind {
            DiffLineKind::Context => {
                let nums = (Some(next_line.0), Some(next_line.1));
                next_line = (next_line.0 + 1, next_line.1 + 1);
                remaining = (remaining.0.saturating_sub(1), remaining.1.saturating_sub(1));
                nums
            }
            DiffLineKind::Removed => {
                let n = Some(next_line.0);
                next_line.0 += 1;
                remaining.0 = remaining.0.saturating_sub(1);
                (n, None)
            }
            DiffLineKind::Added => {
                let n = Some(next_line.1);
                next_line.1 += 1;
                remaining.1 = remaining.1.saturating_sub(1);
                (None, n)
            }
            DiffLineKind::NoNewline => (None, None),
        };
        hunk.lines.push(DiffLine { kind, old_line, new_line, text: rest.to_owned() });
    }

    diff
}

/// Builds an all-added diff for a file svn does not track yet.
pub(crate) fn new_file_diff(path: &str, content: &[u8]) -> FileDiff {
    let mut diff = FileDiff { path: path.to_owned(), ..Default::default() };
    if is_binary(content) {
        diff.binary = true;
        return diff;
    }
    let text = String::from_utf8_lossy(content);
    let (text, truncated) = truncate_at_line(&text, MAX_DIFF_BYTES);
    diff.truncated = truncated;
    if text.is_empty() {
        return diff;
    }

    let lines: Vec<DiffLine> = text
        .lines()
        .zip(1..)
        .map(|(l, n)| DiffLine { kind: DiffLineKind::Added, old_line: None, new_line: Some(n), text: l.to_owned() })
        .collect();
    diff.hunks.push(DiffHunk { header: format!("@@ -0,0 +1,{} @@", lines.len()), lines });
    diff
}

pub(crate) fn is_binary(content: &[u8]) -> bool {
    content[..content.len().min(BINARY_SNIFF_BYTES)].contains(&0)
}

/// `@@ -a,b +c,d @@ …` → ((a, b), (c, d)); a missing count means 1.
fn parse_hunk_header(line: &str) -> Option<((u32, u32), (u32, u32))> {
    let rest = line.strip_prefix("@@ -")?;
    let (ranges, _) = rest.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    Some((parse_range(old)?, parse_range(new)?))
}

fn parse_range(s: &str) -> Option<(u32, u32)> {
    match s.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((s.parse().ok()?, 1)),
    }
}

fn truncate_at_line(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut cut = max;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let cut = text[..cut].rfind('\n').map_or(cut, |i| i + 1);
    (&text[..cut], true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use DiffLineKind::*;

    fn kinds(d: &FileDiff) -> Vec<DiffLineKind> {
        d.hunks.iter().flat_map(|h| h.lines.iter().map(|l| l.kind)).collect()
    }

    #[test]
    fn parses_modified_file() {
        let text = "Index: a.txt\n===================================================================\n--- a.txt\t(revision 1)\n+++ a.txt\t(working copy)\n@@ -1,3 +1,3 @@\n keep\n-old\n+new\n \n";
        let d = parse_unified("a.txt", text);
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(kinds(&d), [Context, Removed, Added, Context]);
        let l = &d.hunks[0].lines;
        assert_eq!((l[1].old_line, l[1].new_line), (Some(2), None));
        assert_eq!((l[2].old_line, l[2].new_line, l[2].text.as_str()), (None, Some(2), "new"));
        assert_eq!((l[3].old_line, l[3].new_line), (Some(3), Some(3)));
    }

    #[test]
    fn content_lines_that_look_like_headers_stay_in_hunk() {
        let text = "--- f\t(revision 1)\n+++ f\t(working copy)\n@@ -1,2 +1,2 @@\n--- not a header\n+++ also content\n-x\n+y\n";
        let d = parse_unified("f", text);
        assert_eq!(kinds(&d), [Removed, Added, Removed, Added]);
        assert_eq!(d.hunks[0].lines[0].text, "-- not a header");
    }

    #[test]
    fn multiple_hunks_and_no_newline_marker() {
        let text = "@@ -1 +1 @@\n-a\n+b\n@@ -10,2 +10,2 @@\n c\n-d\n\\ No newline at end of file\n+e\n\\ No newline at end of file\n";
        let d = parse_unified("f", text);
        assert_eq!(d.hunks.len(), 2);
        assert_eq!(kinds(&d)[2..], [Context, Removed, NoNewline, Added, NoNewline]);
        assert_eq!(d.hunks[1].lines[0].old_line, Some(10));
    }

    #[test]
    fn detects_binary_and_property_changes() {
        let bin = parse_unified("i.png", "Index: i.png\n===\nCannot display: file marked as a binary type.\nsvn:mime-type = application/octet-stream\n");
        assert!(bin.binary && bin.hunks.is_empty());

        let props = parse_unified("d", "Index: d\n===\n--- d\n+++ d\n\nProperty changes on: d\n___________\nAdded: svn:ignore\n## -0,0 +1 ##\n+*.log\n");
        assert!(props.has_property_changes && props.hunks.is_empty());
    }

    #[test]
    fn new_file_and_binary_sniffing() {
        let d = new_file_diff("n.txt", "one\n두울\n".as_bytes());
        assert_eq!(d.hunks[0].header, "@@ -0,0 +1,2 @@");
        assert_eq!(d.hunks[0].lines[1].new_line, Some(2));
        assert!(new_file_diff("b", &[0x89, b'P', 0, 1]).binary);
        assert!(new_file_diff("e", b"").hunks.is_empty());
    }

    #[test]
    fn truncates_on_line_boundary() {
        let (t, cut) = truncate_at_line("aa\nbb\ncc\n", 7);
        assert_eq!((t, cut), ("aa\nbb\n", true));
        assert_eq!(truncate_at_line("short", 10), ("short", false));
    }
}
