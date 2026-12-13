//! 集計、signature、alignment の出力。

pub mod html;

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::align::{AlignedOp, AlignedToken, SessionAlignment};
use crate::assign::Assignment;
use crate::bootstrap::{Bootstrap, ConfidenceInterval};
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
#[derive(Debug, Clone, PartialEq)]
pub struct MetricReport {
    /// 指標の名前
    pub name: String,
    /// 設定を表す 1 行
    pub signature: String,
    /// 全 session の合計
    pub total: Total,
    /// session ごとの結果。session の id の順
    pub sessions: Vec<(String, SessionScore)>,
    /// 全体の誤り率の信頼区間。[`Report::bootstrap`] を呼んだときだけ持つ
    pub interval: Option<ConfidenceInterval>,
}

/// [`evaluate`] の結果。
#[derive(Debug, Clone, PartialEq)]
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
    let (ref_sessions, hyp_sessions, mut warnings) = prepare(reference, hypothesis, metrics)?;
    let sessions = contexts(&ref_sessions, &hyp_sessions, None);
    let session_ids: Vec<&str> = sessions.iter().map(|ctx| ctx.session_id).collect();
    for metric in metrics {
        warnings.extend(metric.session_warnings(&session_ids));
    }

    let scores = run_parallel(&sessions, |ctx| {
        metrics
            .iter()
            .map(|m| m.score(ctx))
            .collect::<Result<Vec<_>>>()
    })?;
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
            signature: metric.signature_for(reference, hypothesis),
            total: total(per_session.iter().map(|(_, s)| s)),
            sessions: per_session,
            interval: None,
        });
    }
    Ok(Report {
        metrics: reports,
        warnings,
    })
}

impl Report {
    /// 指標ごとに、全体の誤り率の信頼区間を session の bootstrap で求めて `interval` に入れる。
    /// session が 1 つしかないときは区間を `None` にし、[`Warning::TooFewSessions`] を足す。
    pub fn bootstrap(&mut self, bootstrap: &Bootstrap) {
        let mut sessions = 0;
        for m in &mut self.metrics {
            sessions = m.sessions.len();
            let scores: Vec<SessionScore> = m.sessions.iter().map(|(_, s)| s.clone()).collect();
            m.interval = Some(ConfidenceInterval {
                bootstrap: *bootstrap,
                interval: bootstrap.interval(&scores),
            });
        }
        if sessions < 2 {
            self.warnings.push(Warning::TooFewSessions { sessions });
        }
    }
}

/// [`align`] の結果。
#[derive(Debug, Clone, PartialEq)]
pub struct AlignReport {
    /// 指標の名前
    pub metric: String,
    /// 設定を表す 1 行
    pub signature: String,
    /// session ごとの alignment。session の id の順
    pub sessions: Vec<SessionAlignment>,
    /// 採点は続けたが、利用者に知らせる事柄。同じものは 1 つにまとめる
    pub warnings: Vec<Warning>,
}

/// ref と hyp の alignment を、session ごとに元の segment の位置に戻して返す。
///
/// 検証と session の扱いは [`evaluate`] と同じ。`session` を渡すと、その session だけを返し、
/// 警告もその session のものだけにする。
///
/// # Errors
///
/// - ref に無い session を `session` に渡したとき、指標が alignment を持たないときは [`Error::Config`]
/// - 指標に必要な key が ref か hyp に無いときは [`Error::MissingKey`]
/// - ref が空のとき、読み込み時の検証に通らないとき、hyp にしか無い session があるときは
///   [`Error::Format`]
pub fn align(
    reference: &[Segment],
    hypothesis: &[Segment],
    metric: &dyn Metric,
    session: Option<&str>,
) -> Result<AlignReport> {
    let (ref_sessions, hyp_sessions, warnings) = prepare(reference, hypothesis, &[metric])?;
    if let Some(id) = session {
        if !ref_sessions.contains_key(id) {
            return Err(Error::Config(format!("session `{id}` is not in ref")));
        }
    }
    let sessions = contexts(&ref_sessions, &hyp_sessions, session);
    let alignments = run_parallel(&sessions, |ctx| metric.align(ctx))?;

    let mut warnings: Vec<Warning> = warnings
        .into_iter()
        .filter(|w| session.is_none_or(|id| warning_session(w).is_none_or(|s| s == id)))
        .collect();
    let mut seen: HashSet<Warning> = warnings.iter().cloned().collect();
    for a in &alignments {
        for w in &a.warnings {
            if seen.insert(w.clone()) {
                warnings.push(w.clone());
            }
        }
    }
    Ok(AlignReport {
        metric: metric.name().to_owned(),
        signature: metric.signature_for(reference, hypothesis),
        sessions: alignments,
        warnings,
    })
}

/// 必要な key の確認と読み込み時の検証を行い、segment を session ごとに分ける。
fn prepare(
    reference: &[Segment],
    hypothesis: &[Segment],
    metrics: &[&dyn Metric],
) -> Result<(Sessions, Sessions, Vec<Warning>)> {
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
    Ok((group(reference), group(hypothesis), warnings))
}

/// session の id ごとの segment。
type Sessions = BTreeMap<String, Vec<Segment>>;

/// ref にある session ごとに、採点に渡す入力を作る。`only` を渡すと、その session だけにする。
fn contexts<'a>(
    reference: &'a Sessions,
    hypothesis: &'a Sessions,
    only: Option<&str>,
) -> Vec<SessionContext<'a>> {
    reference
        .iter()
        .filter(|(id, _)| only.is_none_or(|o| o == id.as_str()))
        .map(|(id, segments)| SessionContext {
            session_id: id,
            reference: segments,
            hypothesis: hypothesis.get(id).map_or(&[], Vec::as_slice),
        })
        .collect()
}

/// 警告が指す session の id。file 全体の警告は `None`。
fn warning_session(w: &Warning) -> Option<&str> {
    match w {
        Warning::MissingHypSession { session_id }
        | Warning::SpeakerOverlap { session_id, .. }
        | Warning::SegmentOverlap { session_id, .. }
        | Warning::UemSessionNotInRef { session_id }
        | Warning::MissingUemSession { session_id } => Some(session_id),
        Warning::StmLabelLines { .. }
        | Warning::SkippedRttmLines { .. }
        | Warning::TooFewSessions { .. } => None,
    }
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

/// DER の時間を JSON の object にする。時間は秒。CLI と Python の結果で同じ形にするために共有する。
pub fn der_json(d: &DerScore) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("rate".into(), d.rate().into());
    map.insert("miss".into(), d.miss.as_secs_f64().into());
    map.insert("false_alarm".into(), d.false_alarm.as_secs_f64().into());
    map.insert("confusion".into(), d.confusion.as_secs_f64().into());
    map.insert("total".into(), d.total.as_secs_f64().into());
    map
}

/// 1 session の結果を JSON の object にする。text の指標は件数と（cp 系なら）話者の対応、
/// DER は時間を持つ。
pub fn session_score_json(score: &SessionScore) -> Map<String, Value> {
    match score {
        SessionScore::Text(t) => {
            let mut map = counts_json(&t.counts);
            if let Some(a) = &t.assignment {
                map.extend(assignment_json(a));
            }
            map
        }
        SessionScore::Der(d) => der_json(d),
    }
}

/// 全 session の合計を JSON の object にする。
pub fn total_json(total: &Total) -> Map<String, Value> {
    match total {
        Total::Text(c) => counts_json(c),
        Total::Der(d) => der_json(d),
    }
}

/// 信頼区間を JSON の object にする。`low`・`high`（求められなかったときは `null`）、
/// `confidence`、`resamples`、`seed` の key を持つ。CLI と Python の結果で同じ形にするために共有する。
pub fn interval_json(ci: &ConfidenceInterval) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("low".into(), ci.interval.map(|i| i.low).into());
    map.insert("high".into(), ci.interval.map(|i| i.high).into());
    map.insert("confidence".into(), ci.bootstrap.confidence().into());
    map.insert("resamples".into(), ci.bootstrap.resamples().into());
    map.insert("seed".into(), ci.bootstrap.seed().into());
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

/// 1 session の alignment を JSON の object にする。CLI と Python で同じ形にするために共有する。
///
/// `session_id`、`metric`、`signature`、`assignment`、`ops` を持つ。cp 系は `unmatched_ref` と
/// `unmatched_hyp` も持ち、それ以外の指標の `assignment` は `null`。`ops` の 1 要素は
/// `{"op": "sub", "ref": [segment, token], "hyp": [segment, token], "ref_token": "…", "hyp_token": "…"}`
/// の形で、`op` は match、sub、del、ins のどれか。`only_errors` なら match を除く。
pub fn alignment_json(
    metric: &str,
    signature: &str,
    a: &SessionAlignment,
    only_errors: bool,
) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("session_id".into(), a.session_id.clone().into());
    map.insert("metric".into(), metric.into());
    map.insert("signature".into(), signature.into());
    match &a.assignment {
        Some(assignment) => map.extend(assignment_json(assignment)),
        None => {
            map.insert("assignment".into(), Value::Null);
        }
    }
    let ops: Vec<Value> = a
        .ops()
        .filter(|op| !only_errors || op.is_error())
        .map(op_json)
        .collect();
    map.insert("ops".into(), ops.into());
    map
}

fn op_json(op: &AlignedOp) -> Value {
    let name = match op {
        AlignedOp::Match { .. } => "match",
        AlignedOp::Sub { .. } => "sub",
        AlignedOp::Del { .. } => "del",
        AlignedOp::Ins { .. } => "ins",
    };
    let mut map = Map::new();
    map.insert("op".into(), name.into());
    let at = |t: &AlignedToken| Value::from(vec![t.at.segment, t.at.token]);
    if let Some(r) = op.reference() {
        map.insert("ref".into(), at(r));
    }
    if let Some(h) = op.hypothesis() {
        map.insert("hyp".into(), at(h));
    }
    if let Some(r) = op.reference() {
        map.insert("ref_token".into(), r.text.clone().into());
    }
    if let Some(h) = op.hypothesis() {
        map.insert("hyp_token".into(), h.text.clone().into());
    }
    Value::Object(map)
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

/// session ごとに `run` を呼ぶ。session を thread に振り分けて並列に計算し、session の順で返す。
fn run_parallel<T: Send>(
    sessions: &[SessionContext<'_>],
    run: impl Fn(&SessionContext<'_>) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(sessions.len())
        .max(1);
    let next = AtomicUsize::new(0);
    // 1 つの session で error が出たら、残りの session は採点しない
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Result<T>>>> =
        Mutex::new((0..sessions.len()).map(|_| None).collect());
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
                    let row = run(ctx);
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
    use crate::metric::{CpErrorRate, ErrorRate};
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
        let wer = ErrorRate::wer(Normalizer::NONE);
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
    fn bootstrap_fills_interval_per_metric() {
        let reference = [seg("a", "x"), seg("b", "1 2 3")];
        let hypothesis = [seg("a", "y"), seg("b", "1 2 3")];
        let wer = ErrorRate::wer(Normalizer::NONE);
        let mut report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        assert_eq!(report.metrics[0].interval, None);
        let b = Bootstrap::new(100, 0.9, 1).unwrap();
        report.bootstrap(&b);
        let ci = report.metrics[0].interval.unwrap();
        assert_eq!(ci.bootstrap, b);
        assert!(ci.interval.is_some());
        assert!(report.warnings.is_empty());
        assert_eq!(
            Value::Object(interval_json(&ConfidenceInterval {
                bootstrap: b,
                interval: None
            })),
            serde_json::json!({"low": null, "high": null, "confidence": 0.9, "resamples": 100, "seed": 1})
        );

        let mut one = evaluate(&reference[..1], &hypothesis[..1], &[&wer]).unwrap();
        one.bootstrap(&b);
        assert_eq!(one.metrics[0].interval.unwrap().interval, None);
        assert_eq!(one.warnings, [Warning::TooFewSessions { sessions: 1 }]);
    }

    #[test]
    fn empty_reference_has_no_rate() {
        let reference = [seg("a", "")];
        let hypothesis = [seg("a", "x y")];
        let wer = ErrorRate::wer(Normalizer::NONE);
        let report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        let total = total_counts(&report.metrics[0]);
        assert_eq!(total.rate(), None);
        assert_eq!(total.ins, 2);
    }

    #[test]
    fn rate_can_exceed_one() {
        let reference = [seg("a", "あ")];
        let hypothesis = [seg("a", "いうえ")];
        let cer = ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore);
        let report = evaluate(&reference, &hypothesis, &[&cer]).unwrap();
        assert_eq!(total_counts(&report.metrics[0]).rate(), Some(3.0));
    }

    #[test]
    fn missing_hyp_session_is_scored_as_empty() {
        let reference = [seg("a", "x y"), seg("b", "z")];
        let hypothesis = [seg("a", "x y")];
        let wer = ErrorRate::wer(Normalizer::NONE);
        let cer = ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore);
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
        let wer = ErrorRate::wer(Normalizer::NONE);
        let report = evaluate(&reference, &hypothesis, &[&wer]).unwrap();
        let m = &report.metrics[0];
        assert_eq!(m.sessions.len(), 200);
        assert!(m.sessions.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(counts(&m.sessions[1].1).del, 1);
        assert_eq!(total_counts(m).del, 100);
    }

    #[test]
    fn errors_are_reported() {
        let wer = ErrorRate::wer(Normalizer::NONE);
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

    fn spk(session: &str, speaker: &str, start: f64, words: &str) -> Segment {
        Segment {
            speaker: Some(speaker.into()),
            start_time: Time::from_secs_f64(start),
            end_time: Time::from_secs_f64(start + 1.0),
            ..seg(session, words)
        }
    }

    /// 行ごとに、持ち主（ref か hyp、segment の番号）と、操作の種類の列を返す。
    fn shape(a: &SessionAlignment) -> Vec<(Side, u32, String)> {
        a.lines
            .iter()
            .map(|l| {
                let kinds: String = l
                    .ops
                    .iter()
                    .map(|op| match op {
                        AlignedOp::Match { .. } => 'm',
                        AlignedOp::Sub { .. } => 's',
                        AlignedOp::Del { .. } => 'd',
                        AlignedOp::Ins { .. } => 'i',
                    })
                    .collect();
                (l.side, l.segment, kinds)
            })
            .collect()
    }

    #[test]
    fn cp_alignment_orders_lines_by_time() {
        let cpwer = CpErrorRate::cpwer(Normalizer::NONE);
        // ref の C は相手がいない。行は持ち主の segment の時刻の順に並ぶ
        let reference = [
            spk("s", "A", 0.0, "a b"),
            spk("s", "C", 2.0, "c"),
            spk("s", "A", 1.0, "d"),
        ];
        let hypothesis = [spk("s", "x", 0.0, "a b"), spk("s", "x", 1.0, "d")];
        let report = align(&reference, &hypothesis, &cpwer, None).unwrap();
        let a = &report.sessions[0];
        assert_eq!(
            shape(a),
            [
                (Side::Reference, 0, "mm".into()),
                (Side::Reference, 2, "m".into()),
                (Side::Reference, 1, "d".into()),
            ]
        );
        assert_eq!(a.assignment.as_ref().unwrap().unmatched_ref, ["C"]);
        assert_eq!(a.counts, counts_of(a));
        assert_eq!(report.signature, cpwer.signature());

        // hyp の z は相手がいない。挿入の行も時刻の順に入る
        let reference = [spk("s", "A", 0.0, "a b"), spk("s", "A", 1.0, "d")];
        let hypothesis = [
            spk("s", "x", 0.0, "a b"),
            spk("s", "z", 0.5, "q r"),
            spk("s", "x", 1.0, "d"),
        ];
        let a = &align(&reference, &hypothesis, &cpwer, None)
            .unwrap()
            .sessions[0];
        assert_eq!(
            shape(a),
            [
                (Side::Reference, 0, "mm".into()),
                (Side::Hypothesis, 1, "ii".into()),
                (Side::Reference, 1, "m".into()),
            ]
        );
        assert_eq!(a.counts, counts_of(a));
    }

    /// 行の操作から数えた件数。
    fn counts_of(a: &SessionAlignment) -> Counts {
        let mut c = Counts::default();
        for op in a.ops() {
            match op {
                AlignedOp::Match { .. } => c.n += 1,
                AlignedOp::Sub { .. } => {
                    c.n += 1;
                    c.sub += 1;
                }
                AlignedOp::Del { .. } => {
                    c.n += 1;
                    c.del += 1;
                }
                AlignedOp::Ins { .. } => c.ins += 1,
            }
        }
        c
    }

    #[test]
    fn alignment_counts_match_evaluate() {
        let reference = [
            spk("s", "A", 0.0, "a b c"),
            spk("s", "B", 1.0, "d e"),
            spk("t", "A", 0.0, "f"),
        ];
        let hypothesis = [
            spk("s", "y", 0.0, "a x c d"),
            spk("s", "x", 1.0, "e"),
            spk("t", "A", 0.0, "g h"),
        ];
        let cpwer = CpErrorRate::cpwer(Normalizer::NONE);
        let wer = ErrorRate::wer(Normalizer::NONE);
        for metric in [&cpwer as &dyn Metric, &wer] {
            let scores = evaluate(&reference, &hypothesis, &[metric]).unwrap();
            let aligned = align(&reference, &hypothesis, metric, None).unwrap();
            for ((_, score), a) in scores.metrics[0].sessions.iter().zip(&aligned.sessions) {
                assert_eq!(counts(score), a.counts);
                assert_eq!(counts_of(a), a.counts);
            }
        }
    }

    #[test]
    fn session_filter_keeps_its_warnings_only() {
        let reference = [seg("a", "x"), seg("b", "y"), seg("c", "z")];
        let hypothesis = [seg("a", "x")];
        let wer = ErrorRate::wer(Normalizer::NONE);
        let all = align(&reference, &hypothesis, &wer, None).unwrap();
        assert_eq!(all.sessions.len(), 3);
        assert_eq!(all.warnings.len(), 2);
        let only = align(&reference, &hypothesis, &wer, Some("b")).unwrap();
        assert_eq!(only.sessions.len(), 1);
        assert_eq!(only.sessions[0].session_id, "b");
        assert_eq!(
            only.warnings,
            [Warning::MissingHypSession {
                session_id: "b".into()
            }]
        );
        assert!(only.sessions[0].lines[0].has_error());
        assert!(only.sessions[0].owner(&only.sessions[0].lines[0]).is_some());
        assert!(matches!(
            align(&reference, &hypothesis, &wer, Some("nope")),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn alignment_to_json() {
        let reference = [spk("s", "A", 0.0, "a b")];
        let hypothesis = [spk("s", "x", 0.0, "a c d")];
        let cpwer = CpErrorRate::cpwer(Normalizer::NONE);
        let report = align(&reference, &hypothesis, &cpwer, None).unwrap();
        let json = Value::Object(alignment_json(
            &report.metric,
            &report.signature,
            &report.sessions[0],
            true,
        ));
        assert_eq!(
            json,
            serde_json::json!({
                "session_id": "s",
                "metric": "cpwer",
                "signature": cpwer.signature(),
                "assignment": {"A": "x"},
                "unmatched_ref": [],
                "unmatched_hyp": [],
                "ops": [
                    {"op": "sub", "ref": [0, 1], "hyp": [0, 1], "ref_token": "b", "hyp_token": "c"},
                    {"op": "ins", "hyp": [0, 2], "hyp_token": "d"}
                ]
            })
        );
        let wer = ErrorRate::wer(Normalizer::NONE);
        let report = align(&reference, &hypothesis, &wer, None).unwrap();
        let json = alignment_json(
            &report.metric,
            &report.signature,
            &report.sessions[0],
            false,
        );
        assert_eq!(json["assignment"], Value::Null);
        assert_eq!(json["ops"].as_array().map(Vec::len), Some(3));
        assert!(!json.contains_key("unmatched_ref"));
    }

    #[test]
    fn metric_without_alignment_is_config_error() {
        struct NoAlign;
        impl Metric for NoAlign {
            fn name(&self) -> &str {
                "der"
            }
            fn requires(&self) -> crate::metric::Requirements {
                crate::metric::Requirements::default()
            }
            fn signature(&self) -> String {
                "DER".into()
            }
            fn score(&self, _: &SessionContext<'_>) -> Result<SessionScore> {
                Ok(SessionScore::Der(DerScore::default()))
            }
        }
        assert!(matches!(
            align(&[seg("a", "x")], &[seg("a", "x")], &NoAlign, None),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn insertion_inside_ref_utterance_keeps_one_line() {
        let reference = [spk("s", "A", 0.0, "a b c"), spk("s", "B", 4.0, "d")];
        let hypothesis = [
            spk("s", "A", 0.0, "a"),
            spk("s", "A", 1.0, "x b c"),
            spk("s", "B", 4.0, "d"),
        ];
        let cpwer = CpErrorRate::cpwer(Normalizer::NONE);
        let wer = ErrorRate::wer(Normalizer::NONE);
        for metric in [&cpwer as &dyn Metric, &wer] {
            let report = align(&reference, &hypothesis, metric, None).unwrap();
            assert_eq!(
                shape(&report.sessions[0]),
                [
                    (Side::Reference, 0, "mimm".into()),
                    (Side::Reference, 1, "m".into()),
                ],
                "{}",
                metric.name()
            );
        }
    }
}
