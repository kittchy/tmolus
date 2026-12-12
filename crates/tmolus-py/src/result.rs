//! 評価の結果を表す Python の class。

use std::fmt::Write as _;

use pyo3::exceptions::{PyIndexError, PyKeyError};
use pyo3::prelude::*;
use serde_json::{Map, Value, json};
use tmolus::metric::SessionScore;
use tmolus::model::Counts;
use tmolus::report::{
    AlignReport, MetricReport, Report, Total, alignment_json, assignment_json, counts_json,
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
}

impl Score {
    /// core の 1 指標の結果から、全体の値を作る。
    pub fn from_metric(m: &MetricReport) -> PyResult<Self> {
        match m.total {
            Total::Text(counts) => Ok(Self {
                counts,
                signature: m.signature.clone(),
            }),
            Total::Der(_) => Err(TmolusError::new_err(format!(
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

/// `evaluate` の結果。`result["cer"]` で指標ごとの全体の値を引く。
#[pyclass(module = "tmolus", name = "Result", frozen)]
pub struct EvalResult {
    /// 指標の名前と全体の結果。渡した指標の順
    scores: Vec<(String, Score)>,
    /// `to_dict` と `to_json` が返す中身
    value: Value,
}

impl EvalResult {
    /// core の結果から作る。
    pub fn from_report(report: &Report) -> PyResult<Self> {
        let mut scores = Vec::with_capacity(report.metrics.len());
        let mut metrics = Map::new();
        let mut sessions: Vec<Map<String, Value>> = Vec::new();
        for m in &report.metrics {
            let score = Score::from_metric(m)?;
            let mut total = counts_json(&score.counts);
            total.insert("signature".into(), m.signature.clone().into());
            metrics.insert(m.name.clone(), Value::Object(total));
            scores.push((m.name.clone(), score));
            // 指標はどれも ref の全 session を同じ順で返すので、番号で行をそろえる
            for (i, (id, score)) in m.sessions.iter().enumerate() {
                if sessions.len() <= i {
                    let mut row = Map::new();
                    row.insert("session_id".into(), id.clone().into());
                    sessions.push(row);
                }
                if let SessionScore::Text(text) = score {
                    let mut detail = counts_json(&text.counts);
                    if let Some(a) = &text.assignment {
                        detail.extend(assignment_json(a));
                    }
                    sessions[i].insert(m.name.clone(), Value::Object(detail));
                }
            }
        }
        let warnings: Vec<String> = report.warnings.iter().map(ToString::to_string).collect();
        Ok(Self {
            scores,
            value: json!({
                "metrics": metrics,
                "sessions": sessions,
                "warnings": warnings,
            }),
        })
    }

    /// 全体の結果の表。
    fn table(&self) -> String {
        let mut out = format!(
            "{:<8} {:>8} {:>8} {:>8} {:>6} {:>6} {:>6}\n",
            "metric", "rate", "errors", "n", "sub", "del", "ins"
        );
        for (name, s) in &self.scores {
            let rate = s
                .counts
                .rate()
                .map_or_else(|| "-".to_owned(), |r| format!("{:.2}%", r * 100.0));
            let c = &s.counts;
            let _ = writeln!(
                out,
                "{name:<8} {rate:>8} {:>8} {:>8} {:>6} {:>6} {:>6}",
                c.errors(),
                c.n,
                c.sub,
                c.del,
                c.ins
            );
        }
        for (_, s) in &self.scores {
            let _ = writeln!(out, "{}", s.signature);
        }
        out.pop();
        out
    }
}

#[pymethods]
impl EvalResult {
    fn __getitem__(&self, name: &str) -> PyResult<Score> {
        self.scores
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| s.clone())
            .ok_or_else(|| PyKeyError::new_err(name.to_owned()))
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
