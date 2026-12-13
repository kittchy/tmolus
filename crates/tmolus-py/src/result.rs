//! 評価の結果を表す Python の class。

use std::fmt::Write as _;

use pyo3::exceptions::{PyIndexError, PyKeyError};
use pyo3::prelude::*;
use serde_json::{Map, Value, json};
use tmolus::bootstrap::{Bootstrap, Interval};
use tmolus::metric::{DerScore as CoreDerScore, JerScore as CoreJerScore};
use tmolus::model::Counts;
use tmolus::report::{
    AlignReport, Comparison as CoreComparison, MetricReport, Report, Total, alignment_json,
    comparison_json, metric_total_json, session_score_json,
};

use crate::TmolusError;
use crate::convert::json_to_py;

/// 1 つの指標の全体の結果。件数は全 session の合計で、率は合計から求める。
#[pyclass(module = "tmolus", frozen)]
#[derive(Debug, Clone)]
pub struct Score {
    counts: Counts,
    #[pyo3(get)]
    signature: String,
    interval: Option<Interval>,
}

impl Score {
    /// core の 1 指標の結果から、全体の値を作る。
    pub fn from_metric(m: &MetricReport) -> PyResult<Self> {
        match m.total {
            Total::Text(counts) => Ok(Self {
                counts,
                signature: m.signature.clone(),
                interval: interval(m),
            }),
            Total::Der(_) | Total::Jer(_) => Err(TmolusError::new_err(format!(
                "metric `{}` is not supported in Python yet",
                m.name
            ))),
        }
    }
}

#[pymethods]
impl Score {
    /// 誤り率。ref の token 数が 0 のときは `None`
    #[getter]
    fn rate(&self) -> Option<f64> {
        self.counts.rate()
    }

    /// 誤りの総数（置換 + 削除 + 挿入）
    #[getter]
    fn errors(&self) -> u64 {
        self.counts.errors()
    }

    /// ref の token 数
    #[getter]
    fn n(&self) -> u64 {
        self.counts.n
    }

    /// 置換の件数
    #[getter]
    fn substitutions(&self) -> u64 {
        self.counts.sub
    }

    /// 削除の件数
    #[getter]
    fn deletions(&self) -> u64 {
        self.counts.del
    }

    /// 挿入の件数
    #[getter]
    fn insertions(&self) -> u64 {
        self.counts.ins
    }

    /// 誤り率の信頼区間 `(low, high)`。`bootstrap` を渡さなかったとき、求められなかったときは `None`
    #[getter]
    fn interval(&self) -> Option<(f64, f64)> {
        self.interval.map(|i| (i.low, i.high))
    }

    fn __repr__(&self) -> String {
        let rate = self
            .counts
            .rate()
            .map_or_else(|| "None".to_owned(), |r| r.to_string());
        format!(
            "Score(rate={rate}, errors={}, n={}, substitutions={}, deletions={}, insertions={})",
            self.counts.errors(),
            self.counts.n,
            self.counts.sub,
            self.counts.del,
            self.counts.ins
        )
    }
}

/// DER の全体の結果。時間は秒で、全 session の合計。率は合計から求める。
#[pyclass(module = "tmolus", frozen)]
#[derive(Debug, Clone)]
pub struct DerScore {
    der: CoreDerScore,
    #[pyo3(get)]
    signature: String,
    interval: Option<Interval>,
}

#[pymethods]
impl DerScore {
    /// 誤り率。ref の発話時間の合計が 0 のときは `None`
    #[getter]
    fn rate(&self) -> Option<f64> {
        self.der.rate()
    }

    /// 話しているのに検出されなかった時間（秒）
    #[getter]
    fn miss(&self) -> f64 {
        self.der.miss.as_secs_f64()
    }

    /// 話していないのに検出された時間（秒）
    #[getter]
    fn false_alarm(&self) -> f64 {
        self.der.false_alarm.as_secs_f64()
    }

    /// 別の話者とされた時間（秒）
    #[getter]
    fn confusion(&self) -> f64 {
        self.der.confusion.as_secs_f64()
    }

    /// ref の発話時間の合計（秒）
    #[getter]
    fn total(&self) -> f64 {
        self.der.total.as_secs_f64()
    }

    /// 誤り率の信頼区間 `(low, high)`。`bootstrap` を渡さなかったとき、求められなかったときは `None`
    #[getter]
    fn interval(&self) -> Option<(f64, f64)> {
        self.interval.map(|i| (i.low, i.high))
    }

    fn __repr__(&self) -> String {
        let rate = self
            .der
            .rate()
            .map_or_else(|| "None".to_owned(), |r| r.to_string());
        format!(
            "DerScore(rate={rate}, miss={}, false_alarm={}, confusion={}, total={})",
            self.miss(),
            self.false_alarm(),
            self.confusion(),
            self.total()
        )
    }
}

/// JER の全体の結果。率は、全 session の ref の話者ごとの誤り率の平均。
/// 話者ごとの値は `Result.sessions` の内訳に入る。
#[pyclass(module = "tmolus", frozen)]
#[derive(Debug, Clone)]
pub struct JerScore {
    jer: CoreJerScore,
    #[pyo3(get)]
    signature: String,
    interval: Option<Interval>,
}

#[pymethods]
impl JerScore {
    /// 誤り率。ref の話者がいないときは `None`
    #[getter]
    fn rate(&self) -> Option<f64> {
        self.jer.rate()
    }

    /// 平均を取った ref の話者の数（全 session の合計）
    #[getter]
    fn speaker_count(&self) -> usize {
        self.jer.speakers.len()
    }

    /// 誤り率の信頼区間 `(low, high)`。`bootstrap` を渡さなかったとき、求められなかったときは `None`
    #[getter]
    fn interval(&self) -> Option<(f64, f64)> {
        self.interval.map(|i| (i.low, i.high))
    }

    fn __repr__(&self) -> String {
        let rate = self
            .jer
            .rate()
            .map_or_else(|| "None".to_owned(), |r| r.to_string());
        format!(
            "JerScore(rate={rate}, speaker_count={})",
            self.speaker_count()
        )
    }
}

/// 指標の結果が持つ信頼区間。
fn interval(m: &MetricReport) -> Option<Interval> {
    m.interval.and_then(|ci| ci.interval)
}

/// 1 つの指標の全体の結果。text の指標は [`Score`]、DER は [`DerScore`]、JER は [`JerScore`]。
#[derive(Debug, Clone)]
enum MetricScore {
    Text(Score),
    Der(DerScore),
    Jer(JerScore),
}

impl MetricScore {
    /// core の 1 指標の結果から、全体の値を作る。
    fn from_metric(m: &MetricReport) -> Self {
        match m.total.clone() {
            Total::Text(counts) => Self::Text(Score {
                counts,
                signature: m.signature.clone(),
                interval: interval(m),
            }),
            Total::Der(der) => Self::Der(DerScore {
                der,
                signature: m.signature.clone(),
                interval: interval(m),
            }),
            Total::Jer(jer) => Self::Jer(JerScore {
                jer,
                signature: m.signature.clone(),
                interval: interval(m),
            }),
        }
    }

    /// Python の `Score`・`DerScore`・`JerScore` にする。
    fn to_py<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        match self {
            Self::Text(s) => Ok(Bound::new(py, s.clone())?.into_any()),
            Self::Der(s) => Ok(Bound::new(py, s.clone())?.into_any()),
            Self::Jer(s) => Ok(Bound::new(py, s.clone())?.into_any()),
        }
    }

    /// 全体の誤り率
    fn rate(&self) -> Option<f64> {
        match self {
            Self::Text(s) => s.counts.rate(),
            Self::Der(s) => s.der.rate(),
            Self::Jer(s) => s.jer.rate(),
        }
    }
}

/// 1 つの指標の、2 つの hyp の差。`compare` の結果から `comparison["wer"]` で引く。
#[pyclass(module = "tmolus", frozen)]
#[derive(Debug, Clone)]
pub struct Difference {
    name: String,
    difference: Option<f64>,
    interval: Option<Interval>,
    a: MetricScore,
    b: MetricScore,
}

#[pymethods]
impl Difference {
    /// 指標の名前
    #[getter]
    fn name(&self) -> &str {
        &self.name
    }

    /// hyp B の誤り率から hyp A の誤り率を引いた値。どちらかの率が無いときは `None`
    #[getter]
    fn difference(&self) -> Option<f64> {
        self.difference
    }

    /// 差の信頼区間 `(low, high)`。session が 1 つのときなど、求められなかったときは `None`
    #[getter]
    fn interval(&self) -> Option<(f64, f64)> {
        self.interval.map(|i| (i.low, i.high))
    }

    /// hyp A の全体の結果
    #[getter]
    fn a<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.a.to_py(py)
    }

    /// hyp B の全体の結果
    #[getter]
    fn b<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        self.b.to_py(py)
    }

    fn __repr__(&self) -> String {
        let opt = |v: Option<f64>| v.map_or_else(|| "None".to_owned(), |v| v.to_string());
        let interval = self
            .interval
            .map_or_else(|| "None".to_owned(), |i| format!("({}, {})", i.low, i.high));
        format!(
            "Difference(name={:?}, difference={}, interval={interval})",
            self.name,
            opt(self.difference)
        )
    }
}

/// `compare` の結果。`comparison["wer"]` で指標ごとの差を引く。
#[pyclass(module = "tmolus", frozen)]
pub struct Comparison {
    /// 指標ごとの差。渡した指標の順
    differences: Vec<Difference>,
    /// 差の区間を求めた設定
    bootstrap: Option<Bootstrap>,
    /// `to_dict` と `to_json` が返す中身
    value: Value,
}

impl Comparison {
    /// core の結果から作る。片方の hyp だけの警告には `hyp A: ` か `hyp B: ` を付ける。
    pub fn from_core(c: &CoreComparison) -> PyResult<Self> {
        let differences = c
            .differences
            .iter()
            .zip(c.a.metrics.iter().zip(&c.b.metrics))
            .map(|(d, (ma, mb))| Difference {
                name: d.name.clone(),
                difference: d.difference,
                interval: d.interval.interval,
                a: MetricScore::from_metric(ma),
                b: MetricScore::from_metric(mb),
            })
            .collect();
        let mut metrics = Map::new();
        for mut m in comparison_json(c) {
            if let Some(obj) = m.as_object_mut() {
                if let Some(Value::String(name)) = obj.remove("name") {
                    metrics.insert(name, m);
                }
            }
        }
        let warnings: Vec<String> = c
            .labeled_warnings()
            .into_iter()
            .map(|(hyp, w)| match hyp {
                Some(h) => format!("hyp {}: {w}", h.to_uppercase()),
                None => w.to_string(),
            })
            .collect();
        Ok(Self {
            differences,
            bootstrap: c.differences.first().map(|d| d.interval.bootstrap),
            value: json!({ "metrics": metrics, "warnings": warnings }),
        })
    }
}

#[pymethods]
impl Comparison {
    fn __getitem__(&self, name: &str) -> PyResult<Difference> {
        self.differences
            .iter()
            .find(|d| d.name == name)
            .cloned()
            .ok_or_else(|| PyKeyError::new_err(name.to_owned()))
    }

    fn __contains__(&self, name: &Bound<'_, PyAny>) -> bool {
        name.extract::<&str>()
            .is_ok_and(|name| self.differences.iter().any(|d| d.name == name))
    }

    /// 指標ごとに A・B の率、差、差の区間を並べた表
    fn __str__(&self) -> String {
        let rate =
            |r: Option<f64>| r.map_or_else(|| "-".to_owned(), |r| format!("{:.2}%", r * 100.0));
        let point =
            |d: Option<f64>| d.map_or_else(|| "-".to_owned(), |d| format!("{:+.2}pt", d * 100.0));
        let mut out = format!(
            "{:<8} {:>8} {:>8} {:>9} {:>22}\n",
            "metric", "hyp A", "hyp B", "B - A", "ci (B - A)"
        );
        for d in &self.differences {
            let ci = d.interval.map_or_else(
                || "-".to_owned(),
                |i| format!("[{:+.2}pt, {:+.2}pt]", i.low * 100.0, i.high * 100.0),
            );
            let _ = writeln!(
                out,
                "{:<8} {:>8} {:>8} {:>9} {:>22}",
                d.name,
                rate(d.a.rate()),
                rate(d.b.rate()),
                point(d.difference),
                ci
            );
        }
        if let Some(b) = &self.bootstrap {
            let _ = write!(out, "ci: paired {b}");
        }
        out
    }

    fn __repr__(&self) -> String {
        let names: Vec<&str> = self.differences.iter().map(|d| d.name.as_str()).collect();
        format!("Comparison(metrics={names:?})")
    }

    /// 採点は続けたが、利用者に知らせる事柄
    #[getter]
    fn warnings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["warnings"])
    }

    /// `metrics`（指標の名前 → `difference`、`interval`、`a`、`b`）と `warnings` を持つ `dict` にする。
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value)
    }

    /// `to_dict` と同じ中身の JSON の文字列にする。
    fn to_json(&self) -> String {
        self.value.to_string()
    }
}

/// `evaluate` の結果。`result["cer"]` で指標ごとの全体の値を引く。
#[pyclass(module = "tmolus", name = "Result", frozen)]
pub struct EvalResult {
    /// 指標の名前と全体の結果。渡した指標の順
    scores: Vec<(String, MetricScore)>,
    /// `to_dict` と `to_json` が返す中身
    value: Value,
    /// 信頼区間を求めたときの設定
    bootstrap: Option<Bootstrap>,
}

impl EvalResult {
    /// core の結果から作る。
    pub fn from_report(report: &Report) -> PyResult<Self> {
        let mut scores = Vec::with_capacity(report.metrics.len());
        let mut metrics = Map::new();
        let mut sessions: Vec<Map<String, Value>> = Vec::new();
        for m in &report.metrics {
            let score = MetricScore::from_metric(m);
            metrics.insert(m.name.clone(), Value::Object(metric_total_json(m)));
            scores.push((m.name.clone(), score));
            // 指標はどれも ref の全 session を同じ順で返すので、番号で行をそろえる
            for (i, (id, score)) in m.sessions.iter().enumerate() {
                if sessions.len() <= i {
                    let mut row = Map::new();
                    row.insert("session_id".into(), id.clone().into());
                    sessions.push(row);
                }
                sessions[i].insert(m.name.clone(), Value::Object(session_score_json(score)));
            }
        }
        let warnings: Vec<String> = report.warnings.iter().map(ToString::to_string).collect();
        Ok(Self {
            scores,
            bootstrap: report
                .metrics
                .iter()
                .find_map(|m| m.interval.map(|ci| ci.bootstrap)),
            value: json!({
                "metrics": metrics,
                "sessions": sessions,
                "warnings": warnings,
            }),
        })
    }

    /// 全体の結果の表。text の指標・DER・JER は列が違うので、表を分ける。
    /// 信頼区間を求めたときは、rate の次に区間の列を置き、最後に求め方の 1 行を足す。
    fn table(&self) -> String {
        let rate =
            |r: Option<f64>| r.map_or_else(|| "-".to_owned(), |r| format!("{:.2}%", r * 100.0));
        let ci = |i: Option<Interval>| -> String {
            if self.bootstrap.is_none() {
                return String::new();
            }
            let cell = i.map_or_else(
                || "-".to_owned(),
                |i| format!("[{:.2}%, {:.2}%]", i.low * 100.0, i.high * 100.0),
            );
            format!(" {cell:>18}")
        };
        let mut text = String::new();
        let mut der = String::new();
        let mut jer = String::new();
        let mut signatures = String::new();
        for (name, s) in &self.scores {
            match s {
                MetricScore::Text(s) => {
                    let c = &s.counts;
                    let _ = writeln!(
                        text,
                        "{name:<8} {:>8}{} {:>8} {:>8} {:>6} {:>6} {:>6}",
                        rate(c.rate()),
                        ci(s.interval),
                        c.errors(),
                        c.n,
                        c.sub,
                        c.del,
                        c.ins
                    );
                    let _ = writeln!(signatures, "{}", s.signature);
                }
                MetricScore::Der(s) => {
                    let _ = writeln!(
                        der,
                        "{name:<8} {:>8}{} {:>9.2} {:>9.2} {:>9.2} {:>9.2}",
                        rate(s.der.rate()),
                        ci(s.interval),
                        s.miss(),
                        s.false_alarm(),
                        s.confusion(),
                        s.total()
                    );
                    let _ = writeln!(signatures, "{}", s.signature);
                }
                MetricScore::Jer(s) => {
                    let _ = writeln!(
                        jer,
                        "{name:<8} {:>8}{} {:>9}",
                        rate(s.jer.rate()),
                        ci(s.interval),
                        s.speaker_count()
                    );
                    let _ = writeln!(signatures, "{}", s.signature);
                }
            }
        }
        let ci_header = if self.bootstrap.is_some() {
            format!(" {:>18}", "ci")
        } else {
            String::new()
        };
        if let Some(b) = &self.bootstrap {
            let _ = writeln!(signatures, "ci: {b}");
        }
        let mut out = String::new();
        if !text.is_empty() {
            let _ = writeln!(
                out,
                "{:<8} {:>8}{} {:>8} {:>8} {:>6} {:>6} {:>6}",
                "metric", "rate", ci_header, "errors", "n", "sub", "del", "ins"
            );
            out += &text;
        }
        if !der.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(
                out,
                "{:<8} {:>8}{} {:>9} {:>9} {:>9} {:>9}",
                "metric", "rate", ci_header, "miss", "fa", "confusion", "total"
            );
            out += &der;
        }
        if !jer.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(
                out,
                "{:<8} {:>8}{} {:>9}",
                "metric", "rate", ci_header, "speakers"
            );
            out += &jer;
        }
        out += &signatures;
        out.pop();
        out
    }
}

#[pymethods]
impl EvalResult {
    fn __getitem__<'py>(&self, py: Python<'py>, name: &str) -> PyResult<Bound<'py, PyAny>> {
        match self.scores.iter().find(|(n, _)| n == name) {
            Some((_, s)) => s.to_py(py),
            None => Err(PyKeyError::new_err(name.to_owned())),
        }
    }

    fn __contains__(&self, name: &Bound<'_, PyAny>) -> bool {
        name.extract::<&str>()
            .is_ok_and(|name| self.scores.iter().any(|(n, _)| n == name))
    }

    fn __str__(&self) -> String {
        self.table()
    }

    fn __repr__(&self) -> String {
        let names: Vec<&str> = self.scores.iter().map(|(n, _)| n.as_str()).collect();
        format!("Result(metrics={names:?})")
    }

    /// session ごとの内訳。1 session 1 要素で、session の id の順
    #[getter]
    fn sessions<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["sessions"])
    }

    /// 採点は続けたが、利用者に知らせる事柄
    #[getter]
    fn warnings<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["warnings"])
    }

    /// `metrics`、`sessions`、`warnings` を持つ `dict` にする。
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value)
    }

    /// `to_dict` と同じ中身の JSON の文字列にする。
    fn to_json(&self) -> String {
        self.value.to_string()
    }
}

/// 1 session の alignment。`ops` の位置は session の中での segment の番号（入力の順）と、
/// その segment の中での token の番号の組。
#[pyclass(module = "tmolus", frozen)]
#[derive(Debug, Clone)]
pub struct Alignment {
    /// `to_dict` と `to_json` が返す中身
    value: Value,
}

#[pymethods]
impl Alignment {
    /// session の id
    #[getter]
    fn session_id<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["session_id"])
    }

    /// 指標の名前
    #[getter]
    fn metric<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["metric"])
    }

    /// 結果に影響する設定を表す 1 行
    #[getter]
    fn signature<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["signature"])
    }

    /// ref の話者から hyp の話者への対応。cp 系以外は `None`
    #[getter]
    fn assignment<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["assignment"])
    }

    /// 編集操作の list。表示の行の順に並ぶ
    #[getter]
    fn ops<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value["ops"])
    }

    fn __repr__(&self) -> String {
        format!(
            "Alignment(session_id={}, metric={}, ops={})",
            self.value["session_id"],
            self.value["metric"],
            self.value["ops"].as_array().map_or(0, Vec::len)
        )
    }

    /// CLI の `--format json` の 1 session と同じ形の `dict` にする。
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value)
    }

    /// `to_dict` と同じ中身の JSON の文字列にする。
    fn to_json(&self) -> String {
        self.value.to_string()
    }
}

/// `align` の結果。session ごとの [`Alignment`] の列で、session の id の順に並ぶ。
#[pyclass(module = "tmolus", frozen)]
pub struct Alignments {
    sessions: Vec<Alignment>,
    warnings: Vec<String>,
}

impl Alignments {
    /// core の結果から作る。
    pub fn from_report(report: &AlignReport) -> Self {
        let sessions = report
            .sessions
            .iter()
            .map(|a| Alignment {
                value: Value::Object(alignment_json(&report.metric, &report.signature, a, false)),
            })
            .collect();
        let warnings = report.warnings.iter().map(ToString::to_string).collect();
        Self { sessions, warnings }
    }

    fn value(&self) -> Value {
        let alignments: Vec<Value> = self.sessions.iter().map(|a| a.value.clone()).collect();
        json!({ "alignments": alignments, "warnings": self.warnings })
    }
}

#[pymethods]
impl Alignments {
    fn __len__(&self) -> usize {
        self.sessions.len()
    }

    fn __getitem__(&self, index: isize) -> PyResult<Alignment> {
        let len = self.sessions.len() as isize;
        let i = if index < 0 { index + len } else { index };
        usize::try_from(i)
            .ok()
            .and_then(|i| self.sessions.get(i))
            .cloned()
            .ok_or_else(|| PyIndexError::new_err("alignment index out of range"))
    }

    fn __iter__<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let items: Vec<Alignment> = self.sessions.clone();
        Ok(pyo3::types::PyList::new(py, items)?
            .as_any()
            .try_iter()?
            .into_any())
    }

    fn __repr__(&self) -> String {
        format!("Alignments(sessions={})", self.sessions.len())
    }

    /// 採点は続けたが、利用者に知らせる事柄
    #[getter]
    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    /// CLI の `--format json` と同じ、`alignments` と `warnings` を持つ `dict` にする。
    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &self.value())
    }

    /// `to_dict` と同じ中身の JSON の文字列にする。
    fn to_json(&self) -> String {
        self.value().to_string()
    }
}
