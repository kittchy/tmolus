//! fuzz target が共有する処理。

use tmolus::io::validate::{Side, validate};
use tmolus::io::{self, Format};

/// 文字列を `format` として読み、読めたら検証と書き出しまで通す。
///
/// 結果は捨てる。panic せずに `Result` が返ることだけを確かめる。
pub fn check(text: &str, format: Format) {
    let Ok(segments) = io::parse(text, format) else {
        return;
    };
    let _ = validate(&segments, Side::Reference);
    let _ = io::to_string(&segments, format);
}
