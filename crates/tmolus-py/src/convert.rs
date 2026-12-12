//! Python の object と JSON の値、segment の列との変換。

use std::path::PathBuf;

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PySequence, PyString, PyTuple};
use serde_json::{Map, Number, Value};
use tmolus::io::{self, Loaded};
use tmolus::model::{Span, Time};
use tmolus::uem::{self, Uem};

use crate::{FormatError, Segments, to_py_err};

/// JSON の値を Python の object にする。
pub fn json_to_py<'py>(py: Python<'py>, value: &Value) -> PyResult<Bound<'py, PyAny>> {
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

/// Python の object を JSON の値にする。JSON で表せない object は `FormatError` にする。
fn py_to_json(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if obj.is_none() {
        return Ok(Value::Null);
    }
    // bool は int の部分型なので、int より先に見る
    if let Ok(b) = obj.cast::<PyBool>() {
        return Ok(Value::Bool(b.is_true()));
    }
    if obj.is_instance_of::<PyInt>() {
        return py_int_to_json(obj);
    }
    if let Ok(f) = obj.cast::<PyFloat>() {
        return Number::from_f64(f.value())
            .map(Value::Number)
            .ok_or_else(|| FormatError::new_err(format!("number must be finite: {obj}")));
    }
    if let Ok(s) = obj.cast::<PyString>() {
        return Ok(Value::String(s.to_str()?.to_owned()));
    }
    if let Ok(dict) = obj.cast::<PyDict>() {
        let mut map = Map::new();
        for (k, v) in dict {
            let key = k
                .cast::<PyString>()
                .map_err(|_| FormatError::new_err(format!("dict key must be a str: {k}")))?;
            map.insert(key.to_str()?.to_owned(), py_to_json(&v)?);
        }
        return Ok(Value::Object(map));
    }
    if obj.is_instance_of::<PyList>() || obj.is_instance_of::<PyTuple>() {
        return obj
            .try_iter()?
            .map(|item| py_to_json(&item?))
            .collect::<PyResult<_>>()
            .map(Value::Array);
    }
    // numpy の整数や小数は int や float の部分型ではないので、__index__ と __float__ で読む
    // __index__ を持つ数は整数なので、i64 にも u64 にも収まらなければ float に丸めず FormatError にする
    if obj.hasattr("__index__")? {
        return py_int_to_json(obj);
    }
    if obj.hasattr("__float__")? {
        if let Some(n) = obj.extract::<f64>().ok().and_then(Number::from_f64) {
            return Ok(Value::Number(n));
        }
    }
    Err(FormatError::new_err(format!(
        "cannot convert {} to JSON",
        obj.get_type().name()?
    )))
}

/// 整数を i64、u64 の順で読む。どちらにも収まらなければ `FormatError` にする。
fn py_int_to_json(obj: &Bound<'_, PyAny>) -> PyResult<Value> {
    if let Ok(i) = obj.extract::<i64>() {
        return Ok(i.into());
    }
    if let Ok(u) = obj.extract::<u64>() {
        return Ok(u.into());
    }
    Err(FormatError::new_err(format!("integer out of range: {obj}")))
}

/// `evaluate` の ref や hyp を segment の列にする。
///
/// file の path、`Segments`、`list[dict]`、session の id と文字列の `dict` を受け付ける。
/// file は読むだけで、検証は評価のときに行う。
pub fn to_segments(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Loaded> {
    if let Ok(segments) = obj.cast::<Segments>() {
        let segments = segments.get();
        return Ok(Loaded {
            segments: segments.inner.clone(),
            warnings: segments.warnings.clone(),
        });
    }
    if let Ok(dict) = obj.cast::<PyDict>() {
        // 1 segment の dict を list に包み忘れると、key が session として採点されてしまう
        if dict.contains("session_id")? {
            return Err(FormatError::new_err(
                "got a single segment dict; wrap segments in a list",
            ));
        }
        let items = dict
            .iter()
            .map(|(id, words)| {
                let mut seg = Map::new();
                seg.insert("session_id".into(), py_to_json(&id)?);
                seg.insert("words".into(), py_to_json(&words)?);
                Ok(Value::Object(seg))
            })
            .collect::<PyResult<_>>()?;
        return from_json(Value::Array(items));
    }
    if obj.is_instance_of::<PyList>() || obj.is_instance_of::<PyTuple>() {
        return from_json(py_to_json(obj)?);
    }
    if let Ok(path) = obj.extract::<PathBuf>() {
        return py.detach(|| io::load(&path, None)).map_err(to_py_err);
    }
    Err(PyTypeError::new_err(format!(
        "expected a path, Segments, list[dict] or dict[str, str], got {}",
        obj.get_type().name()?
    )))
}

/// `evaluate` の `uem` を評価区間にする。
///
/// UEM の file の path か、session の id から `(begin, end)` の組の列への `dict` を受け付ける。
/// 時刻は秒の数値か、数値の文字列。
pub fn to_uem(py: Python<'_>, obj: &Bound<'_, PyAny>) -> PyResult<Uem> {
    if let Ok(dict) = obj.cast::<PyDict>() {
        let mut sessions = std::collections::BTreeMap::new();
        for (id, spans) in dict.iter() {
            let id: String = id
                .extract()
                .map_err(|_| PyTypeError::new_err("uem keys must be session ids (str)"))?;
            let spans = spans
                .try_iter()?
                .map(|pair| {
                    let pair = pair?;
                    let not_pair = || {
                        PyTypeError::new_err(format!(
                            "uem of session `{id}` must be a list of (begin, end) pairs \
                             (tuple or list of length 2)"
                        ))
                    };
                    // 文字列も sequence なので、組として受けない
                    if pair.is_instance_of::<PyString>() {
                        return Err(not_pair());
                    }
                    let seq = pair.cast::<PySequence>().map_err(|_| not_pair())?;
                    if seq.len()? != 2 {
                        return Err(not_pair());
                    }
                    Ok(Span {
                        start: to_time(&seq.get_item(0)?)?,
                        end: to_time(&seq.get_item(1)?)?,
                    })
                })
                .collect::<PyResult<Vec<_>>>()?;
            sessions.insert(id, spans);
        }
        return Uem::new(sessions).map_err(to_py_err);
    }
    if let Ok(path) = obj.extract::<PathBuf>() {
        return py.detach(|| Uem::read(&path)).map_err(to_py_err);
    }
    Err(PyTypeError::new_err(format!(
        "expected a path or dict[str, list[tuple[float, float]]] for uem, got {}",
        obj.get_type().name()?
    )))
}

/// 秒の数値か数値の文字列を時刻にする。
fn to_time(obj: &Bound<'_, PyAny>) -> PyResult<Time> {
    if obj.is_instance_of::<PyBool>() {
        return Err(PyTypeError::new_err("uem times must be numbers, not bool"));
    }
    if let Ok(text) = obj.cast::<PyString>() {
        return uem::parse_time(text.to_str()?).map_err(to_py_err);
    }
    let secs: f64 = obj.extract().map_err(|_| {
        PyTypeError::new_err(format!(
            "uem times must be numbers or numeric strings, got {}",
            obj.get_type()
                .name()
                .map_or_else(|_| "?".into(), |n| n.to_string())
        ))
    })?;
    uem::time_from_secs(secs).map_err(to_py_err)
}

/// SegLST と同じ形の JSON を、警告の無い読み込み結果にする。
fn from_json(value: Value) -> PyResult<Loaded> {
    let segments = io::from_json(value).map_err(to_py_err)?;
    Ok(Loaded {
        segments,
        warnings: Vec::new(),
    })
}
