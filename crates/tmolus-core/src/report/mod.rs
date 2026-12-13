//! 集計、signature、alignment の出力。

pub mod audio;
pub mod html;

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use serde_json::{Map, Value};

use crate::align::{AlignedOp, AlignedToken, SessionAlignment};
use crate::assign::Assignment;
use crate::bootstrap::{Bootstrap, ConfidenceInterval};
use crate::io::validate::{self, Side, Warning};
use crate::metric::{DerScore, JerScore, Metric, SessionContext, SessionScore};
use crate::model::{Counts, Segment};
use crate::{Error, Result};

/// 全 session を合算した結果。件数を足してから率を求める。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Total {
    /// text の指標の件数の合計
    Text(Counts),
    /// DER の時間の合計
    Der(DerScore),
    /// JER の、全 session の ref の話者。率は話者ごとの誤り率の平均
    Jer(JerScore),
}

impl Total {
    /// 合計から求めた誤り率。分母が 0 のときは `None`。
    pub fn rate(&self) -> Option<f64> {
        match self {
            Self::Text(c) => c.rate(),
            Self::Der(d) => d.rate(),
            Self::Jer(j) => j.rate(),
        }
    }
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
        if let Some(w) = self.fill_intervals(bootstrap) {
            self.warnings.push(w);
        }
    }

    /// 指標ごとに信頼区間を `interval` に入れる。session が 2 つ未満なら、その警告を返す。
    fn fill_intervals(&mut self, bootstrap: &Bootstrap) -> Option<Warning> {
        let mut sessions = 0;
        for m in &mut self.metrics {
            sessions = m.sessions.len();
            m.interval = Some(ConfidenceInterval {
                bootstrap: *bootstrap,
                interval: bootstrap.interval(&scores(m)),
            });
        }
        (sessions < 2).then_some(Warning::TooFewSessions { sessions })
    }
}

/// session ごとの結果だけを、session の順に並べる。
fn scores(m: &MetricReport) -> Vec<SessionScore> {
    m.sessions.iter().map(|(_, s)| s.clone()).collect()
}

/// 1 つの指標の、2 つの hyp の差。
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    /// 指標の名前
    pub name: String,
    /// hyp B の誤り率から hyp A の誤り率を引いた値。どちらかの率が無いときは `None`
    pub difference: Option<f64>,
    /// 差の信頼区間（対応のある bootstrap）
    pub interval: ConfidenceInterval,
}

/// [`compare`] の結果。
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// hyp A の結果。指標ごとに信頼区間を持つ
    pub a: Report,
    /// hyp B の結果。指標ごとに信頼区間を持つ
    pub b: Report,
    /// 指標ごとの差。渡した指標の順
    pub differences: Vec<Difference>,
    /// 比べ方についての警告。hyp ごとの警告は `a` と `b` が持つ
    pub warnings: Vec<Warning>,
}

impl Comparison {
    /// すべての警告を、どちらの hyp のものか（`"a"` か `"b"`）と組にして返す。
    /// 両方の hyp に同じ警告があるとき（ref についての警告など）は 1 つにまとめて `None` にする。
    /// 比べ方についての警告も `None` で最後に置く。
    pub fn labeled_warnings(&self) -> Vec<(Option<&'static str>, &Warning)> {
        let mut out = label_warnings(&self.a.warnings, &self.b.warnings);
        out.extend(self.warnings.iter().map(|w| (None, w)));
        out
    }
}

/// 2 つの hyp の警告を、どちらの hyp のものか（`"a"` か `"b"`）と組にして、A、B の順に並べる。
/// 両方にある警告（ref についての警告など）は 1 つにまとめて `None` にする。
pub fn label_warnings<'w>(
    a: &'w [Warning],
    b: &'w [Warning],
) -> Vec<(Option<&'static str>, &'w Warning)> {
    let in_a: HashSet<&Warning> = a.iter().collect();
    let in_b: HashSet<&Warning> = b.iter().collect();
    let mut out = Vec::new();
    for w in a {
        out.push((if in_b.contains(w) { None } else { Some("a") }, w));
    }
    for w in b {
        if !in_a.contains(w) {
            out.push((Some("b"), w));
        }
    }
    out
}

/// 2 つの hyp を同じ ref で採点し、指標ごとに誤り率の差（B − A）とその信頼区間を求める。
///
/// 差の区間は、同じ session の組を両方の hyp に使う対応のある bootstrap で求める。
/// session は ref にあるものをすべて使い、片方の hyp に無い session はその hyp を空として扱う
/// （[`Warning::MissingHypSession`] はその hyp の `warnings` に入る）。
/// session が 1 つしかないときは区間を求めず、[`Warning::TooFewSessions`] を `warnings` に足す。
///
/// # Errors
///
/// [`evaluate`] と同じ。
pub fn compare(
    reference: &[Segment],
    hyp_a: &[Segment],
    hyp_b: &[Segment],
    metrics: &[&dyn Metric],
    bootstrap: &Bootstrap,
) -> Result<Comparison> {
    let mut a = evaluate(reference, hyp_a, metrics)?;
    let mut b = evaluate(reference, hyp_b, metrics)?;
    let warning = a.fill_intervals(bootstrap);
    b.fill_intervals(bootstrap);
    let differences = a
        .metrics
        .iter()
        .zip(&b.metrics)
        .map(|(ma, mb)| {
            let difference = match (ma.total.rate(), mb.total.rate()) {
                (Some(ra), Some(rb)) => Some(rb - ra),
                _ => None,
            };
            Ok(Difference {
                name: ma.name.clone(),
                difference,
                interval: ConfidenceInterval {
                    bootstrap: *bootstrap,
                    interval: bootstrap.difference(&scores(ma), &scores(mb))?,
                },
            })
        })
        .collect::<Result<_>>()?;
    Ok(Comparison {
        a,
        b,
        differences,
        warnings: warning.into_iter().collect(),
    })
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

impl AlignReport {
    /// token をつないで表示するときの区切り。単語の指標（wer、cpwer、tcpwer）は空白、文字の指標は空。
    pub fn token_separator(&self) -> &'static str {
        if self.metric.ends_with("wer") {
            " "
        } else {
            ""
        }
    }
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

/// JER を JSON の object にする。`rate` と話者の数 `speaker_count` を持ち、`per_speaker` なら
/// ref の話者ごとの `speakers`（`reference`、`hypothesis`、`rate`、`intersection`・`union`（秒））も持つ。
/// CLI と Python の結果で同じ形にするために共有する。
pub fn jer_json(j: &JerScore, per_speaker: bool) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("rate".into(), j.rate().into());
    map.insert("speaker_count".into(), j.speakers.len().into());
    if per_speaker {
        let speakers: Vec<Value> = j
            .speakers
            .iter()
            .map(|s| {
                serde_json::json!({
                    "reference": s.reference,
                    "hypothesis": s.hypothesis,
                    "rate": s.rate(),
                    "intersection": s.intersection.as_secs_f64(),
                    "union": s.union.as_secs_f64(),
                })
            })
            .collect();
        map.insert("speakers".into(), speakers.into());
    }
    map
}

/// 1 session の結果を JSON の object にする。text の指標は件数と（cp 系・tcp 系なら）話者の対応、
/// （ORC 系なら）segment ごとの hyp の話者 `segment_assignment`、DER は時間、JER は話者ごとの値を持つ。
pub fn session_score_json(score: &SessionScore) -> Map<String, Value> {
    match score {
        SessionScore::Text(t) => {
            let mut map = counts_json(&t.counts);
            if let Some(a) = &t.assignment {
                map.extend(assignment_json(a));
            }
            if let Some(a) = &t.segment_assignment {
                map.insert("segment_assignment".into(), a.clone().into());
            }
            map
        }
        SessionScore::Der(d) => der_json(d),
        SessionScore::Jer(j) => jer_json(j, true),
    }
}

/// 全 session の合計を JSON の object にする。JER は話者ごとの値を持たない。
pub fn total_json(total: &Total) -> Map<String, Value> {
    match total {
        Total::Text(c) => counts_json(c),
        Total::Der(d) => der_json(d),
        Total::Jer(j) => jer_json(j, false),
    }
}

/// 1 つの指標の全体の結果を JSON の object にする。`signature`、合計の値、
/// 信頼区間を求めていれば `interval` を持つ。CLI と Python の結果で同じ形にするために共有する。
pub fn metric_total_json(m: &MetricReport) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("signature".into(), m.signature.clone().into());
    map.extend(total_json(&m.total));
    if let Some(ci) = &m.interval {
        map.insert("interval".into(), Value::Object(interval_json(ci)));
    }
    map
}

/// 比べた結果を、指標ごとの JSON の object の列にする。各 object は `name`、`difference`
/// （B − A）、差の `interval`、hyp ごとの全体の結果 `a`・`b` を持つ。
pub fn comparison_json(c: &Comparison) -> Vec<Value> {
    c.differences
        .iter()
        .zip(c.a.metrics.iter().zip(&c.b.metrics))
        .map(|(d, (ma, mb))| {
            let mut map = Map::new();
            map.insert("name".into(), d.name.clone().into());
            map.insert("difference".into(), d.difference.into());
            map.insert("interval".into(), Value::Object(interval_json(&d.interval)));
            map.insert("a".into(), Value::Object(metric_total_json(ma)));
            map.insert("b".into(), Value::Object(metric_total_json(mb)));
            Value::Object(map)
        })
        .collect()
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
    let mut der: Option<DerScore> = None;
    let mut jer: Option<JerScore> = None;
    for score in scores {
        match score {
            SessionScore::Text(t) => counts += t.counts,
            SessionScore::Der(d) => *der.get_or_insert_with(DerScore::default) += *d,
            SessionScore::Jer(j) => *jer.get_or_insert_with(JerScore::default) += j.clone(),
        }
    }
    match (der, jer) {
        (Some(d), _) => Total::Der(d),
        (None, Some(j)) => Total::Jer(j),
        (None, None) => Total::Text(counts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metric::{CpErrorRate, ErrorRate};
    use crate::model::Time;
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
            _ => unreachable!(),
        }
    }

    fn total_counts(report: &MetricReport) -> Counts {
        match report.total {
            Total::Text(c) => c,
            _ => unreachable!(),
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
    fn compare_takes_b_minus_a_per_metric() {
        let reference = [seg("a", "x y"), seg("b", "1 2 3 4")];
        let hyp_a = [seg("a", "x z"), seg("b", "1 2 9 9")];
        let hyp_b = [seg("a", "x y"), seg("b", "1 2 3 9")];
        let wer = ErrorRate::wer(Normalizer::NONE);
        let b = Bootstrap::new(200, 0.95, 1).unwrap();
        let c = compare(&reference, &hyp_a, &hyp_b, &[&wer], &b).unwrap();
        assert_eq!(c.differences[0].name, "wer");
        let d = c.differences[0].difference.unwrap();
        assert!((d - (1.0 / 6.0 - 3.0 / 6.0)).abs() < 1e-12, "{d}");
        assert!(c.differences[0].interval.interval.unwrap().high < 0.0);
        assert!(c.a.metrics[0].interval.unwrap().interval.is_some());
        assert!(c.warnings.is_empty());
        let json = comparison_json(&c);
        assert_eq!(json[0]["name"], "wer");
        assert_eq!(json[0]["a"]["errors"], 3);
        assert_eq!(json[0]["b"]["errors"], 1);

        let same = compare(&reference, &hyp_a, &hyp_a, &[&wer], &b).unwrap();
        assert_eq!(same.differences[0].difference, Some(0.0));
        let i = same.differences[0].interval.interval.unwrap();
        assert_eq!((i.low, i.high), (0.0, 0.0));

        let one = compare(&reference[..1], &hyp_a[..1], &hyp_b[..1], &[&wer], &b).unwrap();
        assert_eq!(one.differences[0].interval.interval, None);
        assert_eq!(one.warnings, [Warning::TooFewSessions { sessions: 1 }]);
        assert!(one.a.warnings.is_empty());

        let mut labeled = one.clone();
        let shared = Warning::MissingUemSession {
            session_id: "a".into(),
        };
        let only_b = Warning::MissingHypSession {
            session_id: "a".into(),
        };
        labeled.a.warnings = vec![shared.clone()];
        labeled.b.warnings = vec![shared.clone(), only_b.clone()];
        assert_eq!(
            labeled.labeled_warnings(),
            [
                (None, &shared),
                (Some("b"), &only_b),
                (None, &Warning::TooFewSessions { sessions: 1 })
            ]
        );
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
