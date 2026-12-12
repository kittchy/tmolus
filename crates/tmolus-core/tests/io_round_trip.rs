//! 読んで書いた file が元と同じ内容になることを確かめる。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "テストの helper では失敗をその場で止めてよい"
)]

use std::path::Path;

use serde_json::Value;
use tmolus::io::{self, Format};

/// 数値を f64 に揃える。`0` と `0.0` のように、書き戻しで表記だけ変わる時刻を同じとみなす。
fn normalize(value: Value) -> Value {
    match value {
        Value::Number(n) => n.as_f64().into(),
        Value::Array(items) => Value::Array(items.into_iter().map(normalize).collect()),
        Value::Object(map) => {
            Value::Object(map.into_iter().map(|(k, v)| (k, normalize(v))).collect())
        }
        other => other,
    }
}

fn as_values(text: &str, format: Format) -> Vec<Value> {
    let values: Vec<Value> = match format {
        Format::SegLst => serde_json::from_str(text).unwrap(),
        _ => text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect(),
    };
    values.into_iter().map(normalize).collect()
}

fn check(name: &str, format: Format) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    let original = std::fs::read_to_string(&path).unwrap();
    let segments = io::read(&path).unwrap();
    let written = io::to_string(&segments, format).unwrap();
    assert_eq!(as_values(&written, format), as_values(&original, format));
    // 未知の key は元の file の順で書き戻す
    assert!(written.contains(r#""segment_id":"u1","audio_path":"mtg-001.wav","meta""#));
    // 2 回目以降は文字列まで一致する
    let again = io::to_string(&io::parse(&written, format).unwrap(), format).unwrap();
    assert_eq!(again, written);
}

#[test]
fn seglst_round_trips() {
    check("sample.seglst.json", Format::SegLst);
}

#[test]
fn jsonl_round_trips() {
    check("sample.jsonl", Format::Jsonl);
}

#[test]
fn seglst_and_jsonl_read_the_same_segments() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    assert_eq!(
        io::read(dir.join("sample.seglst.json")).unwrap(),
        io::read(dir.join("sample.jsonl")).unwrap()
    );
}
