//! MeetEval 0.4.3 の出力と、cpWER・tcpWER・ORC-WER の件数と話者の対応を突き合わせる。
//!
//! 期待値は `tools/gen_parity.py meeteval-cpwer`・`meeteval-tcpwer`・`meeteval-orcwer` で作った
//! `tests/parity/meeteval-*/expected.json`。
//! 誤りの総数、ref の token 数、置換・削除・挿入の内訳、話者の対応
//! （ORC 系は segment ごとの hyp の話者）を比べる。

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
use tmolus::metric::{CpErrorRate, Metric, OrcAlgorithm, OrcErrorRate, SessionScore, TcpErrorRate};
use tmolus::report;
use tmolus::text::Normalizer;

/// 期待値を作った MeetEval の版。`tools/gen_parity.py` の `MEETEVAL_VERSION` と揃える
const MEETEVAL_VERSION: &str = "0.4.3";

fn parity_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/parity")
}

fn load(dir: &str, name: &str) -> Value {
    let path = parity_dir().join(dir).join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn strings(value: &Value) -> Vec<String> {
    let mut items: Vec<String> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    items.sort();
    items
}

/// 1 session の結果。期待値との比較と、食い違いの表示に使う。
#[derive(Debug, PartialEq, Eq)]
struct Summary {
    n: u64,
    errors: u64,
    sub: u64,
    del: u64,
    ins: u64,
    assignment: Vec<(String, String)>,
    unmatched_ref: Vec<String>,
    unmatched_hyp: Vec<String>,
    segment_assignment: Vec<Option<String>>,
}

#[test]
fn cpwer_matches_meeteval() {
    let metric = CpErrorRate::cpwer(Normalizer::NONE);
    check("meeteval-cpwer", |_| Box::new(metric));
}

#[test]
fn tcpwer_matches_meeteval() {
    check("meeteval-tcpwer", |case| {
        let collar: f64 = case["collar"].as_str().unwrap().parse().unwrap();
        Box::new(TcpErrorRate::tcpwer(Normalizer::NONE, Some(collar)).unwrap())
    });
}

#[test]
fn orcwer_matches_meeteval() {
    check("meeteval-orcwer", |case| {
        let algorithm = match case["algorithm"].as_str().unwrap() {
            "orcwer" => OrcAlgorithm::Exact,
            "greedy_orcwer" => OrcAlgorithm::Greedy,
            other => panic!("unknown algorithm {other}"),
        };
        Box::new(OrcErrorRate::orcwer(Normalizer::NONE, algorithm))
    });
}

/// `dir` の case を `metric_for` が返す指標で採点し、期待値と比べる。
fn check(dir: &str, metric_for: impl Fn(&Value) -> Box<dyn Metric>) {
    let cases = load(dir, "cases.json");
    let expected = load(dir, "expected.json");
    assert_eq!(expected["tool"], "meeteval");
    assert_eq!(
        expected["version"], MEETEVAL_VERSION,
        "expected.json を tools/gen_parity.py で作り直してください"
    );
    let expected_cases: BTreeMap<&str, &Value> = expected["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["id"].as_str().unwrap(), c))
        .collect();
    let cases = cases.as_array().unwrap();
    assert_eq!(
        cases.len(),
        expected_cases.len(),
        "cases.json と expected.json の case が違います。tools/gen_parity.py で作り直してください"
    );

    let mut mismatches = Vec::new();
    for case in cases {
        let id = case["id"].as_str().unwrap();
        let metric = metric_for(case);
        let reference = io::read(parity_dir().join(case["ref"].as_str().unwrap())).unwrap();
        let hypothesis = io::read(parity_dir().join(case["hyp"].as_str().unwrap())).unwrap();
        let report = report::evaluate(&reference, &hypothesis, &[metric.as_ref()]).unwrap();
        let actual: BTreeMap<&str, Summary> = report.metrics[0]
            .sessions
            .iter()
            .map(|(session_id, score)| {
                let SessionScore::Text(score) = score else {
                    panic!("text の指標の結果ではない");
                };
                let assignment = score.assignment.clone().unwrap_or_default();
                let mut pairs = assignment.pairs.clone();
                pairs.sort();
                let mut unmatched_ref = assignment.unmatched_ref.clone();
                unmatched_ref.sort();
                let mut unmatched_hyp = assignment.unmatched_hyp.clone();
                unmatched_hyp.sort();
                let summary = Summary {
                    n: score.counts.n,
                    errors: score.counts.errors(),
                    sub: score.counts.sub,
                    del: score.counts.del,
                    ins: score.counts.ins,
                    assignment: pairs,
                    unmatched_ref,
                    unmatched_hyp,
                    segment_assignment: score.segment_assignment.clone().unwrap_or_default(),
                };
                (session_id.as_str(), summary)
            })
            .collect();

        let expected_case = expected_cases
            .get(id)
            .unwrap_or_else(|| panic!("{id} が expected.json にありません"));
        let expected_sessions = expected_case["sessions"].as_array().unwrap();
        assert_eq!(actual.len(), expected_sessions.len(), "{id}: session の数");
        for session in expected_sessions {
            let session_id = session["session_id"].as_str().unwrap();
            let mut want = Summary {
                n: session["n"].as_u64().unwrap(),
                errors: session["errors"].as_u64().unwrap(),
                sub: session["substitutions"].as_u64().unwrap(),
                del: session["deletions"].as_u64().unwrap(),
                ins: session["insertions"].as_u64().unwrap(),
                assignment: session
                    .get("assignment")
                    .map(|a| {
                        a.as_array()
                            .unwrap()
                            .iter()
                            .map(|pair| {
                                let side = |i: usize| pair[i].as_str().unwrap().to_owned();
                                (side(0), side(1))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                unmatched_ref: session
                    .get("unmatched_ref")
                    .map(strings)
                    .unwrap_or_default(),
                unmatched_hyp: session
                    .get("unmatched_hyp")
                    .map(strings)
                    .unwrap_or_default(),
                segment_assignment: session
                    .get("segment_assignment")
                    .map(|a| {
                        a.as_array()
                            .unwrap()
                            .iter()
                            .map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
            };
            want.assignment.sort();
            match actual.get(session_id) {
                Some(got) if *got == want => {}
                got => mismatches.push(format!(
                    "{id}/{session_id}:\n  tmolus   {got:?}\n  MeetEval {want:?}"
                )),
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}
