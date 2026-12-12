//! JSONL（1 行 1 segment の JSON）の読み書き。

use super::segment;
use crate::model::Segment;
use crate::{Error, Result};

/// JSONL の文字列を読む。空行は飛ばす。error の番号は 1 から数えた行番号。
pub(super) fn parse(text: &str) -> Result<Vec<Segment>> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(i, line)| {
            let value = serde_json::from_str(line)
                .map_err(|e| Error::Format(format!("line {}: invalid JSON: {e}", i + 1)))?;
            segment::from_value(value, &format!("line {}", i + 1))
        })
        .collect()
}

/// JSONL の文字列にする。
pub(super) fn to_string(segments: &[Segment]) -> String {
    segments
        .iter()
        .map(|s| format!("{}\n", segment::to_value(s)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_lines_are_skipped() {
        let text = "{\"session_id\": \"a\"}\n\n  \n{\"session_id\": \"b\"}\n";
        let segments = parse(text).unwrap();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[1].session_id, "b");
    }

    #[test]
    fn error_names_the_line() {
        let text = "{\"session_id\": \"a\"}\n{\"words\": \"x\"}\n";
        assert!(matches!(parse(text), Err(Error::Format(m)) if m.starts_with("line 2:")));
        assert!(matches!(parse("{\n"), Err(Error::Format(m)) if m.starts_with("line 1:")));
    }
}
