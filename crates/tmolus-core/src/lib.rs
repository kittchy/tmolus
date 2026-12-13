//! tmolus の計算の本体。Python にも CLI にも依存しない。
//!
//! 1 session の処理は、読み込み（[`io`]）、正規化と tokenize（[`text`]）、
//! 話者の対応（[`assign`]）、alignment（[`align`]）、指標の計算（[`metric`]）、
//! 集計と出力（[`report`]）の順に流れる。信頼区間は [`bootstrap`] が求める。DER の評価区間は [`uem`] が読む。session ごとに独立して計算する。

// core は library として使われるので標準出力に書かない。警告は戻り値で返す
#![deny(clippy::print_stdout, clippy::print_stderr)]

pub mod align;
pub mod assign;
pub mod bootstrap;
pub mod error;
pub mod io;
pub mod metric;
pub mod model;
pub mod report;
pub mod text;
pub mod timeline;
pub mod uem;

pub use error::{Error, Result};
