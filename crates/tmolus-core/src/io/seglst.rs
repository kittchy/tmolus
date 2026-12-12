//! SegLST（segment の object の JSON 配列）の読み書き。

use serde_json::Value;

use super::segment;
use crate::model::Segment;
use crate::{Error, Result};

/// SegLST の文字列を読む。
pub(super) fn parse(text: &str) -> Result<Vec<Segment>> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| Error::Format(format!("invalid JSON: {e}")))?;
    let Value::Array(items) = value else {
        return Err(Error::Format("SegLST must be a JSON array".into()));
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| segment::from_value(v, i))
        .collect()
}

/// SegLST の文字列にする。1 行に 1 segment を書く。
pub(super) fn to_string(segments: &[Segment]) -> String {
    if segments.is_empty() {
        return "[]\n".into();
    }
    let lines: Vec<String> = segments
        .iter()
        .map(|s| format!("  {}", segment::to_value(s)))
        .collect();
    format!("[\n{}\n]\n", lines.join(",\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_level_must_be_array() {
        assert!(matches!(
            parse(r#"{"session_id": "s"}"#),
            Err(Error::Format(_))
        ));
        assert!(matches!(parse("[{]"), Err(Error::Format(_))));
    }

    #[test]
    fn empty_list_round_trips() {
        assert_eq!(parse(&to_string(&[])).unwrap(), vec![]);
    }
}
