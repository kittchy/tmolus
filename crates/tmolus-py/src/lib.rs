//! tmolus の Python binding。`tmolus._tmolus` として読み込まれる。

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

create_exception!(_tmolus, TmolusError, PyException, "tmolus の例外の親。");
create_exception!(
    _tmolus,
    FormatError,
    TmolusError,
    "file が読めない、または形式が正しくない。"
);
create_exception!(
    _tmolus,
    MissingKeyError,
    TmolusError,
    "選んだ指標に必要な key が入力に無い。"
);
create_exception!(
    _tmolus,
    ConfigError,
    TmolusError,
    "引数の組み合わせが不正。"
);

/// core の error を、対応する Python の例外に変える。
pub fn to_py_err(err: tmolus_core::Error) -> PyErr {
    let msg = err.to_string();
    match err {
        tmolus_core::Error::Format(_) => FormatError::new_err(msg),
        tmolus_core::Error::MissingKey { .. } => MissingKeyError::new_err(msg),
        tmolus_core::Error::Config(_) => ConfigError::new_err(msg),
    }
}

#[pymodule]
mod _tmolus {
    #[pymodule_export]
    use super::{ConfigError, FormatError, MissingKeyError, TmolusError};

    use pyo3::prelude::*;

    #[pymodule_init]
    fn init(m: &Bound<'_, PyModule>) -> PyResult<()> {
        m.add("__version__", env!("CARGO_PKG_VERSION"))
    }
}
