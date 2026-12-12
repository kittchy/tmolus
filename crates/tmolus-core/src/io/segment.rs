//! 1 segment と JSON の object の変換。SegLST と JSONL が共有する。

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::model::{LabelValue, Segment, Time};
use crate::{Error, Result};

/// JSON の値を segment にする。`at` は error の文面に出す位置（`segment 0` や `line 1`）。
pub(super) fn from_value(value: Value, at: &str) -> Result<Segment> {
    let Value::Object(mut obj) = value else {
        return Err(err(at, "segment must be an object"));
    };
    let session_id = take_string(&mut obj, "session_id", at)?.ok_or_else(|| {
        if obj.contains_key("recording_id") {
            err(
                at,
                "missing key `session_id`; it has `recording_id`, so it may be a Lhotse manifest: \
                 specify the format `lhotse`",
            )
        } else {
            err(at, "missing key `session_id`")
        }
    })?;
    let speaker = take_string(&mut obj, "speaker", at)?;
    let start_time = take_time(&mut obj, "start_time", at)?;
    let end_time = take_time(&mut obj, "end_time", at)?;
    let words = match obj.shift_remove("words") {
        None => None,
        Some(Value::String(s)) => Some(s),
        // 単語ごとの時刻つきの list は、tcp 系の段階で対応する（DD の U13）
        Some(Value::Array(_)) => {
            return Err(err(at, "`words` as a list is not supported yet"));
        }
        Some(_) => return Err(err(at, "`words` must be a string")),
    };
    let labels = match obj.shift_remove("labels") {
        None => BTreeMap::new(),
        Some(Value::Object(map)) => map
            .into_iter()
            .map(|(k, v)| Ok((k.clone(), to_label(v, &k, at)?)))
            .collect::<Result<_>>()?,
        Some(_) => return Err(err(at, "`labels` must be an object")),
    };
    Ok(Segment {
        session_id,
        speaker,
        start_time,
        end_time,
        words,
        labels,
        extra: obj,
    })
}

/// segment を JSON の object にする。値が `None` の key と空の `labels` は書かない。
pub(super) fn to_value(segment: &Segment) -> Value {
    let mut obj = Map::new();
    obj.insert("session_id".into(), segment.session_id.clone().into());
    if let Some(speaker) = &segment.speaker {
        obj.insert("speaker".into(), speaker.clone().into());
    }
    if let Some(t) = segment.start_time {
        obj.insert("start_time".into(), t.as_secs_f64().into());
    }
    if let Some(t) = segment.end_time {
        obj.insert("end_time".into(), t.as_secs_f64().into());
    }
    if let Some(words) = &segment.words {
        obj.insert("words".into(), words.clone().into());
    }
    if !segment.labels.is_empty() {
        let labels = segment
            .labels
            .iter()
            .map(|(k, v)| (k.clone(), from_label(v)))
            .collect();
        obj.insert("labels".into(), Value::Object(labels));
    }
    for (k, v) in &segment.extra {
        obj.insert(k.clone(), v.clone());
    }
    Value::Object(obj)
}

pub(super) fn take_string(
    obj: &mut Map<String, Value>,
    key: &str,
    at: &str,
) -> Result<Option<String>> {
    match obj.shift_remove(key) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(err(at, &format!("`{key}` must be a string"))),
    }
}

pub(super) fn take_time(obj: &mut Map<String, Value>, key: &str, at: &str) -> Result<Option<Time>> {
    match obj.shift_remove(key) {
        None => Ok(None),
        Some(Value::Number(n)) => seconds(n.as_f64(), key, at),
        // MeetEval は Decimal を保つため、時刻を "1.25" のような文字列で書く
        Some(Value::String(s)) => match s.trim().parse::<f64>() {
            Ok(secs) if secs.is_finite() => seconds(Some(secs), key, at),
            _ => Err(err(at, &format!("`{key}` must be a number of seconds"))),
        },
        Some(_) => Err(err(at, &format!("`{key}` must be a number of seconds"))),
    }
}

fn seconds(secs: Option<f64>, key: &str, at: &str) -> Result<Option<Time>> {
    secs.filter(|secs| *secs >= 0.0)
        .and_then(Time::from_secs_f64)
        .map(Some)
        .ok_or_else(|| err(at, &format!("`{key}` must be 0 or more and in range")))
}

fn to_label(value: Value, key: &str, at: &str) -> Result<LabelValue> {
    match value {
        Value::String(s) => Ok(LabelValue::String(s)),
        Value::Bool(b) => Ok(LabelValue::Bool(b)),
        Value::Number(n) => Ok(LabelValue::Number(n)),
        Value::Array(items) => items
            .into_iter()
            .map(|v| match v {
                Value::String(s) => Ok(s),
                _ => Err(err(at, &format!("label `{key}` must be a list of strings"))),
            })
            .collect::<Result<_>>()
            .map(LabelValue::List),
        _ => Err(err(
            at,
            &format!("label `{key}` must be a string, a list of strings, a bool or a number"),
        )),
    }
}

fn from_label(value: &LabelValue) -> Value {
    match value {
        LabelValue::String(s) => s.clone().into(),
        LabelValue::List(items) => items.clone().into(),
        LabelValue::Bool(b) => (*b).into(),
        LabelValue::Number(n) => Value::Number(n.clone()),
    }
}

pub(super) fn err(at: &str, msg: &str) -> Error {
    Error::Format(format!("{at}: {msg}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn known_keys_go_to_fields() {
        let seg = from_value(
            json!({
                "session_id": "mtg-001", "speaker": "A",
                "start_time": 12.30, "end_time": 15.82,
                "words": "来週の定例",
                "labels": {"emotion": "neutral", "topic": ["schedule", "time"],
                           "filler": true, "score": 3},
                "audio_path": "a.wav"
            }),
            "segment 0",
        )
        .unwrap();
        assert_eq!(seg.session_id, "mtg-001");
        assert_eq!(seg.speaker.as_deref(), Some("A"));
        assert_eq!(seg.start_time, Some(Time::from_micros(12_300_000)));
        assert_eq!(seg.end_time, Some(Time::from_micros(15_820_000)));
        assert_eq!(seg.words.as_deref(), Some("来週の定例"));
        assert_eq!(
            seg.labels["topic"],
            LabelValue::List(vec!["schedule".into(), "time".into()])
        );
        assert_eq!(seg.labels["filler"], LabelValue::Bool(true));
        assert_eq!(seg.labels["score"], LabelValue::Number(3.into()));
        assert_eq!(seg.extra["audio_path"], "a.wav");
        assert_eq!(seg.extra.len(), 1);
    }

    #[test]
    fn optional_keys_may_be_missing() {
        let seg = from_value(json!({"session_id": "s"}), "segment 0").unwrap();
        assert_eq!(seg.speaker, None);
        assert_eq!(seg.start_time, None);
        assert_eq!(seg.words, None);
        assert!(seg.labels.is_empty());
        assert_eq!(to_value(&seg), json!({"session_id": "s"}));
    }

    #[test]
    fn string_times_are_seconds() {
        let seg = from_value(
            json!({"session_id": "s", "start_time": "1.25", "end_time": " 2 "}),
            "segment 0",
        )
        .unwrap();
        assert_eq!(seg.start_time, Some(Time::from_micros(1_250_000)));
        assert_eq!(seg.end_time, Some(Time::from_micros(2_000_000)));
    }

    #[test]
    fn invalid_values_are_format_errors() {
        let cases = [
            json!([]),
            json!({"words": "a"}),
            json!({"session_id": 1}),
            json!({"session_id": "s", "speaker": null}),
            json!({"session_id": "s", "start_time": "abc"}),
            json!({"session_id": "s", "start_time": "inf"}),
            json!({"session_id": "s", "start_time": "-1"}),
            json!({"session_id": "s", "end_time": 1e300}),
            json!({"session_id": "s", "start_time": -1.0}),
            json!({"session_id": "s", "words": ["a", "b"]}),
            json!({"session_id": "s", "labels": []}),
            json!({"session_id": "s", "labels": {"a": null}}),
            json!({"session_id": "s", "labels": {"a": [1]}}),
        ];
        for case in cases {
            assert!(
                matches!(from_value(case.clone(), "line 3"), Err(Error::Format(m)) if m.starts_with("line 3:")),
                "{case}"
            );
        }
    }
}
