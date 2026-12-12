//! 評価の結果を表す Python の class。

use std::fmt::Write as _;

use pyo3::exceptions::PyKeyError;
use pyo3::prelude::*;
use serde_json::{Map, Value, json};
use tmolus_core::metric::SessionScore;
use tmolus_core::model::Counts;
use tmolus_core::report::{MetricReport, Report, Total};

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
                    // cp 系の話者の対応。CLI の `--per-session` の JSON と同じ形にする
                    if let Some(a) = &text.assignment {
                        let pairs: Map<String, Value> = a
                            .pairs
                            .iter()
                            .map(|(r, h)| (r.clone(), h.clone().into()))
                            .collect();
                        detail.insert("assignment".into(), pairs.into());
                        detail.insert("unmatched_ref".into(), a.unmatched_ref.clone().into());
                        detail.insert("unmatched_hyp".into(), a.unmatched_hyp.clone().into());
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

fn counts_json(c: &Counts) -> Map<String, Value> {
    let Value::Object(map) = json!({
        "rate": c.rate(),
        "errors": c.errors(),
        "n": c.n,
        "substitutions": c.sub,
        "deletions": c.del,
        "insertions": c.ins,
    }) else {
        unreachable!("json! of an object literal is an object")
    };
    map
}
