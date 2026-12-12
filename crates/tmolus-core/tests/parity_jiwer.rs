//! jiwer 4.0.0 の出力と、WER / CER の件数を突き合わせる。
//!
//! 期待値は `tools/gen_parity.py jiwer` で作った `tests/parity/jiwer/expected.json`。
//! 比べるのは誤りの総数と ref の token 数だけで、置換・削除・挿入の内訳は比べない。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "テストの helper では失敗をその場で止めてよい"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;
use tmolus::metric::{ErrorRate, Metric, SessionScore};
use tmolus::model::{Counts, Segment};
use tmolus::report::{self, Total};
use tmolus::text::{CerSpace, Normalizer};

/// 期待値を作った jiwer の版。`tools/gen_parity.py` の `JIWER_VERSION` と揃える
const JIWER_VERSION: &str = "4.0.0";

fn load(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/parity/jiwer")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 1 case を、発話 1 つだけの 1 session にする。
fn segment(session_id: &str, words: &str) -> Segment {
    Segment {
        session_id: session_id.into(),
        speaker: None,
        start_time: None,
        end_time: None,
        words: Some(words.into()),
        labels: BTreeMap::new(),
        extra: serde_json::Map::new(),
    }
}

fn counts(score: &SessionScore) -> Counts {
    match score {
        SessionScore::Text(t) => t.counts,
        SessionScore::Der(_) => panic!("text の指標の結果ではない"),
    }
}

/// `key` の指標を全 case で採点し、session ごとと合計の `n` と `errors` を期待値と比べる。
fn check(metric: &dyn Metric, key: &str) {
    let cases = load("cases.json");
    let expected = load("expected.json");
    let cases = cases.as_array().unwrap();
    let field = |case: &Value, k: &str| case[k].as_str().unwrap().to_owned();
    let reference: Vec<Segment> = cases
        .iter()
        .map(|c| segment(&field(c, "id"), &field(c, "ref")))
        .collect();
    let hypothesis: Vec<Segment> = cases
        .iter()
        .map(|c| segment(&field(c, "id"), &field(c, "hyp")))
        .collect();

    let report = report::evaluate(&reference, &hypothesis, &[metric]).unwrap();
    let result = &report.metrics[0];
    let actual: BTreeMap<&str, Counts> = result
        .sessions
        .iter()
        .map(|(id, score)| (id.as_str(), counts(score)))
        .collect();

    assert_eq!(expected["tool"], "jiwer");
    assert_eq!(
        expected["version"], JIWER_VERSION,
        "expected.json を tools/gen_parity.py で作り直してください"
    );
    let expected_cases = expected["cases"].as_array().unwrap();
    let mut expected_ids: Vec<&str> = expected_cases
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    expected_ids.sort_unstable();
    assert_eq!(
        actual.keys().copied().collect::<Vec<_>>(),
        expected_ids,
        "cases.json と expected.json の case が違います。tools/gen_parity.py で作り直してください"
    );
    let (mut n_total, mut errors_total) = (0, 0);
    let mut mismatches = Vec::new();
    for case in expected_cases {
        let id = case["id"].as_str().unwrap();
        let n = case[key]["n"].as_u64().unwrap();
        let errors = case[key]["errors"].as_u64().unwrap();
        let got = actual[id];
        if (got.n, got.errors()) != (n, errors) {
            mismatches.push(format!(
                "{id}: tmolus n={} errors={}, jiwer n={n} errors={errors}",
                got.n,
                got.errors()
            ));
        }
        n_total += n;
        errors_total += errors;
    }
    assert!(mismatches.is_empty(), "{key}:\n{}", mismatches.join("\n"));

    let Total::Text(total) = result.total else {
        panic!("text の指標の合計ではない");
    };
    assert_eq!((total.n, total.errors()), (n_total, errors_total));
}

#[test]
fn wer_matches_jiwer() {
    check(&ErrorRate::wer(Normalizer::NONE), "wer");
}

#[test]
fn cer_space_count_matches_jiwer() {
    check(
        &ErrorRate::cer(Normalizer::NONE, CerSpace::Count),
        "cer_space_count",
    );
}
