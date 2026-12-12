//! core が返す error。Python では同名の例外に対応する。

use std::fmt;

/// core が返す error。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// file が読めない、または形式が正しくない。Python の `FormatError` に対応する。
    Format(String),
    /// 選んだ指標に必要な key が入力に無い。Python の `MissingKeyError` に対応する。
    MissingKey {
        /// key を必要とする指標の名前
        metric: String,
        /// 足りない key の名前
        key: String,
    },
    /// 引数の組み合わせが不正。Python の `ConfigError` に対応する。
    Config(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(msg) => write!(f, "format error: {msg}"),
            Self::MissingKey { metric, key } => {
                write!(f, "metric `{metric}` requires key `{key}`")
            }
            Self::Config(msg) => write!(f, "config error: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

/// core の関数が返す `Result`。
pub type Result<T> = std::result::Result<T, Error>;
