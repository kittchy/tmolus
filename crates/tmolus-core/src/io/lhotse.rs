//! Lhotse の SupervisionSet（SupervisionSegment の manifest）の読み込み。

use serde_json::Value;

use super::segment::{err, take_string, take_time};
use crate::model::{Segment, Time};
use crate::{Error, Result};

/// SegLST の key と同じ名前の key。extra に入れると書き出しで本来の値を上書きするので受け付けない
const SEGLST_KEYS: [&str; 5] = ["session_id", "start_time", "end_time", "words", "labels"];

/// Lhotse の manifest の文字列を読む。
///
/// 先頭の空白を除いて `[` で始まれば JSON の配列（error の位置は 0 から数えた `segment N`）、
/// そうでなければ 1 行 1 object（error の位置は 1 から数えた `line N`、空行は飛ばす）として読む。
pub(super) fn parse(text: &str) -> Result<Vec<Segment>> {
    if text.trim_start().starts_with('[') {
        let value: Value =
            serde_json::from_str(text).map_err(|e| Error::Format(format!("invalid JSON: {e}")))?;
        let Value::Array(items) = value else {
            return Err(Error::Format("Lhotse manifest must be a JSON array".into()));
        };
        return items
            .into_iter()
            .enumerate()
            .map(|(i, v)| from_value(v, &format!("segment {i}")))
            .collect();
    }
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(i, line)| {
            let at = format!("line {}", i + 1);
            let value = serde_json::from_str(line)
                .map_err(|e| Error::Format(format!("{at}: invalid JSON: {e}")))?;
            from_value(value, &at)
        })
        .collect()
}

/// SupervisionSegment の 1 つを segment にする。`at` は error の文面に出す位置。
///
/// `recording_id`・`start`・`duration` は必須。`speaker` と `text` は無いか null なら `None`。
/// 残りの key（`id`、`channel`、`alignment` など）は同じ名前のまま extra に入れる。
fn from_value(value: Value, at: &str) -> Result<Segment> {
    let Value::Object(mut obj) = value else {
        return Err(err(at, "supervision must be an object"));
    };
    if let Some(key) = SEGLST_KEYS.iter().find(|k| obj.contains_key(**k)) {
        return Err(err(
            at,
            &format!("unexpected key `{key}` in a Lhotse manifest; it may be SegLST or JSONL"),
        ));
    }
    let session_id = take_string(&mut obj, "recording_id", at)?
        .ok_or_else(|| err(at, "missing key `recording_id`"))?;
    let speaker = take_nullable_string(&mut obj, "speaker", at)?;
    let words = take_nullable_string(&mut obj, "text", at)?;
    let start = take_time(&mut obj, "start", at)?.ok_or_else(|| err(at, "missing key `start`"))?;
    let duration =
        take_time(&mut obj, "duration", at)?.ok_or_else(|| err(at, "missing key `duration`"))?;
    let end = start
        .as_micros()
        .checked_add(duration.as_micros())
        .map(Time::from_micros)
        .ok_or_else(|| err(at, "`start` + `duration` is out of range"))?;
    Ok(Segment {
        session_id,
        speaker,
        start_time: Some(start),
        end_time: Some(end),
        words,
        labels: Default::default(),
        extra: obj,
    })
}

/// 文字列の key を取り出す。null は無いのと同じに扱う。
fn take_nullable_string(
    obj: &mut serde_json::Map<String, Value>,
    key: &str,
    at: &str,
) -> Result<Option<String>> {
    if obj.get(key).is_some_and(Value::is_null) {
        obj.shift_remove(key);
        return Ok(None);
    }
    take_string(obj, key, at)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const LINE: &str = r#"{"id": "ES2004a-0001", "recording_id": "ES2004a", "start": 12.3, "duration": 3.52, "channel": 0, "text": "okay let's start", "speaker": "A", "language": "English", "alignment": {"word": [["okay", 12.3, 0.4, 1.0]]}}"#;

    #[test]
    fn keys_map_to_segment() {
        let segments = parse(&format!("{LINE}\n")).unwrap();
        assert_eq!(segments.len(), 1);
        let seg = &segments[0];
        assert_eq!(seg.session_id, "ES2004a");
        assert_eq!(seg.speaker.as_deref(), Some("A"));
        assert_eq!(seg.start_time, Some(Time::from_micros(12_300_000)));
        assert_eq!(seg.end_time, Some(Time::from_micros(15_820_000)));
        assert_eq!(seg.words.as_deref(), Some("okay let's start"));
        assert!(seg.labels.is_empty());
        assert_eq!(seg.extra["id"], "ES2004a-0001");
        assert_eq!(seg.extra["channel"], 0);
        assert_eq!(seg.extra["language"], "English");
        assert_eq!(
            seg.extra["alignment"],
            json!({"word": [["okay", 12.3, 0.4, 1.0]]})
        );
        assert_eq!(seg.extra.len(), 4);
    }

    #[test]
    fn end_time_is_added_in_micros() {
        // 0.1 + 0.2 は f64 では 0.30000000000000004 になるが、マイクロ秒で足すので 0.3 秒ちょうど
        let text = r#"{"recording_id": "r", "start": 0.1, "duration": 0.2}"#;
        let seg = &parse(text).unwrap()[0];
        assert_eq!(seg.end_time, Some(Time::from_micros(300_000)));
    }

    #[test]
    fn missing_or_null_speaker_and_text_are_none() {
        let text = "{\"recording_id\": \"r\", \"start\": 0, \"duration\": 1}\n\n\
                    {\"recording_id\": \"r\", \"start\": 1, \"duration\": 1, \"speaker\": null, \"text\": null}\n";
        let segments = parse(text).unwrap();
        assert_eq!(segments.len(), 2);
        for seg in &segments {
            assert_eq!(seg.speaker, None);
            assert_eq!(seg.words, None);
            assert!(seg.extra.is_empty());
        }
    }

    #[test]
    fn json_array_is_read() {
        let text = format!("  [{LINE}, {LINE}]");
        assert_eq!(parse(&text).unwrap().len(), 2);
        assert!(matches!(
            parse(r#"[{"recording_id": "r", "start": 0}]"#),
            Err(Error::Format(m)) if m.starts_with("segment 0:")
        ));
    }

    #[test]
    fn invalid_values_are_format_errors() {
        let cases = [
            r#"{"start": 0, "duration": 1}"#,
            r#"{"recording_id": "r", "duration": 1}"#,
            r#"{"recording_id": "r", "start": 0}"#,
            r#"{"recording_id": 1, "start": 0, "duration": 1}"#,
            r#"{"recording_id": "r", "start": -1, "duration": 1}"#,
            r#"{"recording_id": "r", "start": 0, "duration": -1}"#,
            r#"{"recording_id": "r", "start": 0, "duration": 1, "speaker": 3}"#,
            r#"{"recording_id": "r", "start": 0, "duration": 1, "text": ["a"]}"#,
            r#"{"recording_id": "r", "start": 0, "duration": 1, "words": "a"}"#,
            r#"{"session_id": "s", "recording_id": "r", "start": 0, "duration": 1}"#,
            r#"{"recording_id": "r", "start": 9e12, "duration": 9e12}"#,
            "[]x",
            "3",
            "{",
        ];
        for case in cases {
            let text = format!("\n{case}\n");
            assert!(
                matches!(parse(&text), Err(Error::Format(_))),
                "{case}: {:?}",
                parse(&text)
            );
        }
        assert!(matches!(
            parse("\n{\"recording_id\": \"r\"}\n"),
            Err(Error::Format(m)) if m.starts_with("line 2:")
        ));
    }
}
