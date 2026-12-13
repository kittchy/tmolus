//! DER の miss、false alarm、confusion、ref の発話時間の合計を、既存ツールの値と突き合わせる。
//!
//! case は `tests/parity/der/cases.json`。期待値は `tools/gen_parity.py` で作った
//! - `expected.pyannote.json`（pyannote.metrics 4.3.0、全 case）
//! - `expected.md-eval.json`（md-eval-22.pl、`md_eval` が true の case）
//!
//! case の `collar_width` は全幅の秒数で、tmolus と pyannote.metrics にはそのまま渡し、
//! md-eval の `-c` には半分を渡している（U3）。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "テストの helper では失敗をその場で止めてよい"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;
use tmolus::io;
use tmolus::metric::{Der, DerOverlap, SessionScore};
use tmolus::report;
use tmolus::uem::Uem;

/// 期待値を作った pyannote.metrics の版。`tools/gen_parity.py` の `PYANNOTE_METRICS_VERSION` と揃える
const PYANNOTE_METRICS_VERSION: &str = "4.3.0";

/// 期待値を作った pyannote.core と scipy の版。`tools/gen_parity.py` の `PYANNOTE_CORE_VERSION`、
/// `SCIPY_VERSION` と揃える
const PYANNOTE_DEPENDENCIES: [(&str, &str); 2] = [("pyannote.core", "6.1.0"), ("scipy", "1.18.1")];

/// md-eval-22.pl の sha256。`tools/gen_parity.py` の `MD_EVAL_SHA256` と揃える
const MD_EVAL_SHA256: &str = "872aa955cbc3d57e6d4fd6fe2e699791739c1cb716cc89105bb4717415b9400d";

/// pyannote.metrics との許容差（秒）。tmolus はマイクロ秒の整数で、pyannote.metrics は float で足す
const PYANNOTE_TOLERANCE: f64 = 1e-6;

/// md-eval との許容差（秒）。md-eval は秒を小数 6 桁で出力する
const MD_EVAL_TOLERANCE: f64 = 1e-5;

fn parity_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/parity")
}

fn load(name: &str) -> Value {
    let path = parity_dir().join("der").join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 1 session の秒数。miss、false alarm、confusion、ref の発話時間の合計の順。
type Seconds = [f64; 4];

/// case を tmolus で採点し、session ごとの秒数を返す。
fn score(case: &Value) -> BTreeMap<String, Seconds> {
    let reference = io::read(parity_dir().join(case["ref"].as_str().unwrap())).unwrap();
    let hypothesis = io::read(parity_dir().join(case["hyp"].as_str().unwrap())).unwrap();
    let overlap = DerOverlap::from_name(case["overlap"].as_str().unwrap()).unwrap();
    let mut metric = Der::new(case["collar_width"].as_f64().unwrap(), overlap).unwrap();
    if let Some(uem) = case["uem"].as_str() {
        metric = metric.with_uem(Uem::read(parity_dir().join(uem)).unwrap());
    }
    let report = report::evaluate(&reference, &hypothesis, &[&metric]).unwrap();
    report.metrics[0]
        .sessions
        .iter()
        .map(|(session_id, score)| {
            let SessionScore::Der(d) = score else {
                panic!("DER の結果ではない");
            };
            let secs = [d.miss, d.false_alarm, d.confusion, d.total].map(|t| t.as_secs_f64());
            (session_id.clone(), secs)
        })
        .collect()
}

/// 期待値の 1 case を session ごとの秒数にする。
fn expected_sessions(case: &Value) -> BTreeMap<String, Seconds> {
    case["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let secs =
                ["miss", "false_alarm", "confusion", "total"].map(|k| s[k].as_f64().unwrap());
            (s["session_id"].as_str().unwrap().to_owned(), secs)
        })
        .collect()
}

/// `select` を満たす case を tmolus で採点し、`expected` と比べる。食い違いはまとめて報告する。
fn check(expected: &Value, select: impl Fn(&Value) -> bool, tolerance: f64) {
    let cases = load("cases.json");
    let cases: Vec<&Value> = cases
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| select(c))
        .collect();
    let expected_cases: BTreeMap<&str, &Value> = expected["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["id"].as_str().unwrap(), c))
        .collect();
    assert_eq!(
        cases.len(),
        expected_cases.len(),
        "cases.json と期待値の case が違います。tools/gen_parity.py で作り直してください"
    );

    let mut mismatches = Vec::new();
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let expected_case = expected_cases
            .get(id)
            .unwrap_or_else(|| panic!("{id} が期待値にありません"));
        let actual = score(case);
        let want = expected_sessions(expected_case);
        assert_eq!(
            actual.keys().collect::<Vec<_>>(),
            want.keys().collect::<Vec<_>>(),
            "{id}: session"
        );
        for (session_id, w) in &want {
            let a = &actual[session_id];
            if a.iter().zip(w).any(|(a, w)| (a - w).abs() > tolerance) {
                mismatches.push(format!(
                    "{id} {session_id}: tmolus {a:?}, 期待値 {w:?}（miss, false alarm, confusion, total）"
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn der_matches_pyannote_metrics() {
    let expected = load("expected.pyannote.json");
    assert_eq!(expected["tool"], "pyannote.metrics");
    assert_eq!(
        expected["version"], PYANNOTE_METRICS_VERSION,
        "expected.pyannote.json を tools/gen_parity.py で作り直してください"
    );
    for (package, version) in PYANNOTE_DEPENDENCIES {
        assert_eq!(
            expected["dependencies"][package], version,
            "{package} の版が違います。expected.pyannote.json を tools/gen_parity.py で作り直してください"
        );
    }
    check(&expected, |_| true, PYANNOTE_TOLERANCE);
}

#[test]
fn der_matches_md_eval() {
    let expected = load("expected.md-eval.json");
    assert_eq!(expected["tool"], "md-eval-22.pl");
    assert_eq!(
        expected["sha256"], MD_EVAL_SHA256,
        "expected.md-eval.json を tools/gen_parity.py で作り直してください"
    );
    check(
        &expected,
        |c| c["md_eval"].as_bool().unwrap(),
        MD_EVAL_TOLERANCE,
    );
}
