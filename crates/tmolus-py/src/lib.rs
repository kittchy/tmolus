//! tmolus の Python binding。`tmolus._tmolus` として読み込まれる。

use std::path::PathBuf;

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList};
use serde_json::Value;
use tmolus_core::io::{self, Format};
use tmolus_core::model::Segment;

create_exception!(tmolus, TmolusError, PyException, "tmolus の例外の親。");
create_exception!(
    tmolus,
    FormatError,
    TmolusError,
    "file が読めない、または形式が正しくない。"
);
create_exception!(
    tmolus,
    MissingKeyError,
    TmolusError,
    "選んだ指標に必要な key が入力に無い。"
);
create_exception!(tmolus, ConfigError, TmolusError, "引数の組み合わせが不正。");

/// core の error を、対応する Python の例外に変える。
pub fn to_py_err(err: tmolus_core::Error) -> PyErr {
    let msg = err.to_string();
    match err {
        tmolus_core::Error::Format(_) => FormatError::new_err(msg),
        tmolus_core::Error::MissingKey { .. } => MissingKeyError::new_err(msg),
        tmolus_core::Error::Config(_) => ConfigError::new_err(msg),
    }
}

/// 読み込んだ segment の列。`load` が返す。
#[pyclass(module = "tmolus", frozen)]
pub struct Segments {
    inner: Vec<Segment>,
}

#[pymethods]
impl Segments {
    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn __repr__(&self) -> String {
        let mut sessions: Vec<&str> = self.inner.iter().map(|s| s.session_id.as_str()).collect();
        sessions.sort_unstable();
        sessions.dedup();
        format!(
            "Segments(segments={}, sessions={})",
            self.inner.len(),
            sessions.len()
        )
    }

    /// SegLST と同じ形の `list[dict]` にする。
    fn to_list<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        json_to_py(py, &io::to_json(&self.inner))
    }
}

/// file を読んで検証する。形式は `format` で指定し、無ければ拡張子で決める。
#[pyfunction]
#[pyo3(signature = (path, *, format = None))]
fn load(py: Python<'_>, path: PathBuf, format: Option<&str>) -> PyResult<Segments> {
    let format: Option<Format> = format.map(str::parse).transpose().map_err(to_py_err)?;
    let inner = py
        .detach(|| {
            let segments = match format {
                Some(f) => io::read_as(&path, f),
                None => io::read(&path),
            }?;
            // 警告は ref と hyp を揃えて評価するときに結果へ載せるので、ここでは error だけを見る
            io::validate::validate(&segments)?;
            Ok(segments)
        })
        .map_err(to_py_err)?;
    Ok(Segments { inner })
}

/// JSON の値を Python の object にする。
fn json_to_py<'py>(py: Python<'py>, value: &Value) -> PyResult<Bound<'py, PyAny>> {
    Ok(match value {
        Value::Null => py.None().into_bound(py),
        Value::Bool(b) => b.into_pyobject(py)?.to_owned().into_any(),
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.into_pyobject(py)?.into_any(),
            (_, Some(u)) => u.into_pyobject(py)?.into_any(),
            _ => n.as_f64().unwrap_or(f64::NAN).into_pyobject(py)?.into_any(),
        },
        Value::String(s) => s.into_pyobject(py)?.into_any(),
        Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_to_py(py, item)?)?;
            }
            list.into_any()
        }
        Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k, json_to_py(py, v)?)?;
            }
            dict.into_any()
        }
    })
}

#[pymodule]
mod _tmolus {
    #[pymodule_export]
    use super::{ConfigError, FormatError, MissingKeyError, Segments, TmolusError, load};

    use pyo3::prelude::*;

    #[pymodule_init]
    fn init(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add("__version__", env!("CARGO_PKG_VERSION"))
    }
}
