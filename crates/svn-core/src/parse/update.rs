use crate::model::UpdateResult;

/// The path of an `svn update` notification line such as `U    a.txt`: four
/// status columns, a space, then the path. `None` for other lines
/// (`Updating '.':`, `At revision 3.`, `Summary of conflicts:`, …).
pub(crate) fn notification(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    if bytes.len() < 6 || bytes[4] != b' ' {
        return None;
    }
    let cols = &line[..4];
    let valid = cols.bytes().all(|c| b"ADUCGERB ".contains(&c)) && cols.bytes().any(|c| c != b' ');
    valid.then(|| (cols, &line[5..]))
}

pub(crate) fn parse_update(stdout: &str) -> UpdateResult {
    let mut result = UpdateResult::default();
    for line in stdout.lines() {
        if let Some(rev) = line.strip_prefix("Updated to revision ").or_else(|| line.strip_prefix("At revision ")) {
            result.revision = rev.trim_end_matches('.').parse().ok();
        } else if line.starts_with("Restored '") {
            result.restored += 1;
        } else if let Some((cols, path)) = notification(line) {
            let c = cols.as_bytes();
            // Columns: text, properties, lock broken, tree conflict.
            if c[0] == b'C' || c[1] == b'C' || c[3] == b'C' {
                result.conflicts.push(path.to_owned());
            } else {
                result.changed += 1;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_update_with_conflicts() {
        let out = "Updating '.':\nD    g.txt\nU    d/h.txt\nC    f.txt\n C   p.txt\n   C gone\nA    새 파일 @1.txt\nRestored 'm.txt'\nUpdated to revision 12.\nSummary of conflicts:\n  Text conflicts: 1\n";
        let r = parse_update(out);
        assert_eq!(r.revision, Some(12));
        assert_eq!(r.changed, 3);
        assert_eq!(r.restored, 1);
        assert_eq!(r.conflicts, ["f.txt", "p.txt", "gone"]);
    }

    #[test]
    fn parses_up_to_date() {
        let r = parse_update("Updating '.':\nAt revision 7.\n");
        assert_eq!(r, UpdateResult { revision: Some(7), ..Default::default() });
    }
}
