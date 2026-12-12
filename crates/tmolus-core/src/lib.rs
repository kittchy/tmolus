//! tmolus の計算の本体。Python にも CLI にも依存しない。
//!
//! 1 session の処理は、読み込み（[`io`]）、正規化と tokenize（[`text`]）、
//! 話者の対応（[`assign`]）、alignment（[`align`]）、指標の計算（[`metric`]）、
//! 集計と出力（[`report`]）の順に流れる。session ごとに独立して計算する。

pub mod align;
pub mod assign;
pub mod error;
pub mod io;
pub mod metric;
pub mod model;
pub mod report;
pub mod text;

pub use error::{Error, Result};
