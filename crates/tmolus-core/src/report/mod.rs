//! 集計、signature、alignment の出力。

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::assign::Assignment;
use crate::io::validate::{self, Side, Warning};
use crate::metric::{DerScore, Metric, SessionContext, SessionScore};
use crate::model::{Counts, Segment, Time};
use crate::{Error, Result};

/// 全 session を合算した結果。件数を足してから率を求める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Total {
    /// text の指標の件数の合計
    Text(Counts),
    /// DER の時間の合計
    Der(DerScore),
}

/// 1 つの指標の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricReport {
    /// 指標の名前
    pub name: String,
    /// 設定を表す 1 行
    pub signature: String,
    /// 全 session の合計
    pub total: Total,
    /// session ごとの結果。session の id の順
    pub sessions: Vec<(String, SessionScore)>,
}

/// [`evaluate`] の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// 指標ごとの結果。渡した指標の順
    pub metrics: Vec<MetricReport>,
    /// 採点は続けたが、利用者に知らせる事柄。同じものは 1 つにまとめる
    pub warnings: Vec<Warning>,
}

/// ref と hyp を、指標ごとに全体と session ごとに採点する。
///
/// 必要な key の確認と読み込み時の検証を先に行う。session は ref にあるものをすべて採点し、
/// hyp に無い session は hyp を空として扱う。session をまたいで並列に計算する。
///
/// # Errors
///
/// - 指標が 1 つも無いときは [`Error::Config`]
/// - 指標に必要な key が ref か hyp に無いときは [`Error::MissingKey`]
/// - ref が空のとき、読み込み時の検証に通らないとき、hyp にしか無い session があるときは
///   [`Error::Format`]
/// - 指標の [`Metric::score`] が返した error はそのまま返す
pub fn evaluate(
    reference: &[Segment],
    hypothesis: &[Segment],
    metrics: &[&dyn Metric],
) -> Result<Report> {
    if metrics.is_empty() {
        return Err(Error::Config("no metric is selected".into()));
    }
    if reference.is_empty() {
        return Err(Error::Format("reference has no segments".into()));
    }
    for metric in metrics {
        let requires = metric.requires();
        requires.check(metric.name(), reference)?;
        requires.check(metric.name(), hypothesis)?;
    }
    let mut warnings = validate::validate(reference, Side::Reference)?;
    warnings.extend(validate::validate(hypothesis, Side::Hypothesis)?);
    warnings.extend(validate::check_sessions(reference, hypothesis)?);

    let ref_sessions = group(reference);
    let hyp_sessions = group(hypothesis);
    let sessions: Vec<SessionContext<'_>> = ref_sessions
        .iter()
        .map(|(id, segments)| SessionContext {
            session_id: id,
            reference: segments,
            hypothesis: hyp_sessions.get(id).map_or(&[], Vec::as_slice),
        })
        .collect();

    let scores = score_parallel(&sessions, metrics)?;
    let mut seen: HashSet<Warning> = warnings.iter().cloned().collect();
    let mut reports = Vec::with_capacity(metrics.len());
    for (m, metric) in metrics.iter().enumerate() {
        let per_session: Vec<(String, SessionScore)> = sessions
            .iter()
            .zip(&scores)
            .map(|(ctx, row)| (ctx.session_id.to_owned(), row[m].clone()))
            .collect();
        for (_, score) in &per_session {
            if let SessionScore::Text(text) = score {
                for w in &text.warnings {
                    if seen.insert(w.clone()) {
                        warnings.push(w.clone());
                    }
                }
            }
        }
        reports.push(MetricReport {
            name: metric.name().to_owned(),
            signature: metric.signature(),
            total: total(per_session.iter().map(|(_, s)| s)),
            sessions: per_session,
        });
    }
    Ok(Report {
        metrics: reports,
        warnings,
    })
}

/// 件数を JSON の object にする。CLI と Python の結果で同じ形にするために共有する。
pub fn counts_json(c: &Counts) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("rate".into(), c.rate().into());
    map.insert("errors".into(), c.errors().into());
    map.insert("n".into(), c.n.into());
    map.insert("substitutions".into(), c.sub.into());
    map.insert("deletions".into(), c.del.into());
    map.insert("insertions".into(), c.ins.into());
    map
}

/// 話者の対応を JSON の object にする。`assignment`（ref の話者 → hyp の話者）、
/// `unmatched_ref`、`unmatched_hyp` の 3 つの key を持つ。
pub fn assignment_json(a: &Assignment) -> Map<String, Value> {
    let pairs: Map<String, Value> = a
        .pairs
        .iter()
        .map(|(r, h)| (r.clone(), h.clone().into()))
        .collect();
    let mut map = Map::new();
    map.insert("assignment".into(), pairs.into());
    map.insert("unmatched_ref".into(), a.unmatched_ref.clone().into());
    map.insert("unmatched_hyp".into(), a.unmatched_hyp.clone().into());
    map
}

/// segment を session の id ごとに分ける。入力の順は保つ。
fn group(segments: &[Segment]) -> BTreeMap<String, Vec<Segment>> {
    let mut map: BTreeMap<String, Vec<Segment>> = BTreeMap::new();
    for seg in segments {
        map.entry(seg.session_id.clone())
            .or_default()
            .push(seg.clone());
    }
    map
}

/// session ごとに全指標を採点する。session を thread に振り分けて並列に計算する。
fn score_parallel(
    sessions: &[SessionContext<'_>],
    metrics: &[&dyn Metric],
) -> Result<Vec<Vec<SessionScore>>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(sessions.len())
        .max(1);
    let next = AtomicUsize::new(0);
    // 1 つの session で error が出たら、残りの session は採点しない
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Result<Vec<SessionScore>>>>> =
        Mutex::new(vec![None; sessions.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(ctx) = sessions.get(i) else {
                        break;
                    };
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let row: Result<Vec<SessionScore>> =
                        metrics.iter().map(|m| m.score(ctx)).collect();
                    if row.is_err() {
                        failed.store(true, Ordering::Relaxed);
                    }
                    // thread の panic は thread::scope が呼び出し元へ伝えるので、poison は無視してよい
                    results.lock().unwrap_or_else(PoisonError::into_inner)[i] = Some(row);
                }
            });
        }
    });
    let rows = results.into_inner().unwrap_or_else(PoisonError::into_inner);
    if let Some(err) = rows.iter().flatten().find_map(|r| r.as_ref().err()) {
        return Err(err.clone());
    }
    rows.into_iter()
        .map(|row| row.ok_or_else(|| Error::Config("a session was not scored".into()))?)
        .collect()
}

/// session ごとの結果を合算する。
fn total<'a>(scores: impl Iterator<Item = &'a SessionScore>) -> Total {
    let mut counts = Counts::default();
    let mut der = DerScore::default();
    let mut is_der = false;
    for score in scores {
        match score {
            SessionScore::Text(t) => counts += t.counts,
            SessionScore::Der(d) => {
                is_der = true;
                der = DerScore {
                    miss: add(der.miss, d.miss),
                    false_alarm: add(der.false_alarm, d.false_alarm),
                    confusion: add(der.confusion, d.confusion),
                    total: add(der.total, d.total),
                };
            }
        }
    }
    if is_der {
        Total::Der(der)
    } else {
        Total::Text(counts)
    }
}

fn add(a: Time, b: Time) -> Time {
    Time::from_micros(a.as_micros().saturating_add(b.as_micros()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metric::ErrorRate;
    use crate::text::{CerSpace, Normalizer};

    fn seg(session: &str, words: &str) -> Segment {
        Segment {
            session_id: session.into(),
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
            SessionScore::Der(_) => unreachable!(),
        }
    }

    fn total_counts(report: &MetricReport) -> Counts {
        match report.total {
            Total::Text(c) => c,
            Total::Der(_) => unreachable!(),
        }
    }

    #[test]
    fn assignment_and_counts_to_json() {
        let a = Assignment {
            pairs: vec![("A".into(), "y".into())],
            unmatched_ref: vec!["C".into()],
            unmatched_hyp: vec![],
        };
        assert_eq!(
            Value::Object(assignment_json(&a)),
            serde_json::json!({"assignment": {"A": "y"}, "unmatched_ref": ["C"], "unmatched_hyp": []})
        );
        let empty = counts_json(&Counts {
            ins: 2,
            ..Counts::default()
        });
        assert_eq!(empty["rate"], Value::Null);
        assert_eq!(empty["errors"], 2);
    }

    #[test]
    fn sessions_are_summed_before_rate() {
        // a: 1 語中 1 語の誤り、b: 9 語中 0 語の誤り。率の平均（50%）ではなく 10%
        let reference = [seg("a", "x"), seg("b", "1 2 3 4 5 6 7 8 9")];
        let hypothesis = [seg("b", "1 2 3 4 5 6 7 8 9"), seg("a", "y")];
        let wer = ErrorRate::wer(Normalizer::None);
        let report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        let m = &report.metrics[0];
        assert_eq!(m.name, "wer");
        assert_eq!(m.signature, wer.signature());
        assert_eq!(total_counts(m).rate(), Some(0.1));
        let ids: Vec<&str> = m.sessions.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(counts(&m.sessions[0].1).rate(), Some(1.0));
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn empty_reference_has_no_rate() {
        let reference = [seg("a", "")];
        let hypothesis = [seg("a", "x y")];
        let wer = ErrorRate::wer(Normalizer::None);
        let report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        let total = total_counts(&report.metrics[0]);
        assert_eq!(total.rate(), None);
        assert_eq!(total.ins, 2);
    }

    #[test]
    fn rate_can_exceed_one() {
        let reference = [seg("a", "あ")];
        let hypothesis = [seg("a", "いうえ")];
        let cer = ErrorRate::cer(Normalizer::None, CerSpace::Ignore);
        let report = evaluate(&reference, &hypothesis, &[&cer]).unwrap();
        assert_eq!(total_counts(&report.metrics[0]).rate(), Some(3.0));
    }

    #[test]
    fn missing_hyp_session_is_scored_as_empty() {
        let reference = [seg("a", "x y"), seg("b", "z")];
        let hypothesis = [seg("a", "x y")];
        let wer = ErrorRate::wer(Normalizer::None);
        let cer = ErrorRate::cer(Normalizer::None, CerSpace::Ignore);
        let report = evaluate(&reference, &hypothesis, &[&wer, &cer]).unwrap();
        assert_eq!(counts(&report.metrics[0].sessions[1].1).del, 1);
        assert_eq!(total_counts(&report.metrics[1]).n, 3);
        assert_eq!(
            report.warnings,
            [Warning::MissingHypSession {
                session_id: "b".into()
            }]
        );
    }

    #[test]
    fn many_sessions_are_scored_in_order() {
        let reference: Vec<Segment> = (0..200).map(|i| seg(&format!("{i:03}"), "a b")).collect();
        let hypothesis: Vec<Segment> = (0..200)
            .map(|i| seg(&format!("{i:03}"), if i % 2 == 0 { "a b" } else { "a" }))
            .collect();
        let wer = ErrorRate::wer(Normalizer::None);
        let report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        let m = &report.metrics[0];
        assert_eq!(m.sessions.len(), 200);
        assert!(m.sessions.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(counts(&m.sessions[1].1).del, 1);
        assert_eq!(total_counts(m).del, 100);
    }

    #[test]
    fn errors_are_reported() {
        let wer = ErrorRate::wer(Normalizer::None);
        let mut no_words = seg("a", "");
        no_words.words = None;
        assert_eq!(
            evaluate(&[no_words], &[seg("a", "x")], &[&wer]),
            Err(Error::MissingKey {
                metric: "wer".into(),
                key: "words".into()
            })
        );
        assert!(matches!(
            evaluate(&[seg("a", "x")], &[seg("c", "x")], &[&wer]),
            Err(Error::Format(_))
        ));
        assert!(matches!(
            evaluate(&[seg("a", "x")], &[seg("a", "x")], &[]),
            Err(Error::Config(_))
        ));
        assert!(matches!(evaluate(&[], &[], &[&wer]), Err(Error::Format(_))));
    }
}
