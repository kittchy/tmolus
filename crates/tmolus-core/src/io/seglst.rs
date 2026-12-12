//! SegLST（segment の object の JSON 配列）の読み書き。

use serde_json::Value;

use super::segment;
use crate::model::Segment;
use crate::{Error, Result};

/// SegLST の文字列を読む。error の `segment N` は 0 から数えた配列の番号。
pub(super) fn parse(text: &str) -> Result<Vec<Segment>> {
    parse_with(text, "SegLST", segment::from_value)
}

/// JSON の配列の文字列を、要素ごとに `to_segment` で segment にして読む。
/// `name` は配列でないときの error に出す形式の名前。
pub(super) fn parse_with(
    text: &str,
    name: &str,
    to_segment: fn(Value, &str) -> Result<Segment>,
) -> Result<Vec<Segment>> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| Error::Format(format!("invalid JSON: {e}")))?;
    from_value_with(value, name, to_segment)
}

/// SegLST の JSON の値を読む。
pub(super) fn from_value(value: Value) -> Result<Vec<Segment>> {
    from_value_with(value, "SegLST", segment::from_value)
}

/// JSON の配列を、要素ごとに `to_segment` で segment にして読む。
/// `to_segment` に渡す位置は 0 から数えた `segment N`。`name` は配列でないときの error に出す形式の名前。
pub(super) fn from_value_with(
    value: Value,
    name: &str,
    to_segment: fn(Value, &str) -> Result<Segment>,
) -> Result<Vec<Segment>> {
    let Value::Array(items) = value else {
        return Err(Error::Format(format!("{name} must be a JSON array")));
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, v)| to_segment(v, &format!("segment {i}")))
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
            Err(Error::Format(m)) if m == "SegLST must be a JSON array"
        ));
        assert!(matches!(
            from_value_with(Value::Null, "Lhotse manifest", segment::from_value),
            Err(Error::Format(m)) if m == "Lhotse manifest must be a JSON array"
        ));
        assert!(matches!(parse("[{]"), Err(Error::Format(_))));
    }

    #[test]
    fn empty_list_round_trips() {
        assert_eq!(parse(&to_string(&[])).unwrap(), vec![]);
    }
}
