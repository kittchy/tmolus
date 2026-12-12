//! STM・RTTM・CTM が共有する、1 行 1 record の text の読み書きの規則（DD 3 章）。

use serde_json::Value;

use crate::model::{Segment, Time};
use crate::{Error, Result};

/// 列の区切り。空白のうち space と tab だけを区切りとする。
fn is_sep(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// error の文面に出す位置。file 名があれば行番号の前に付ける。
#[derive(Debug, Clone, Copy)]
pub(super) struct Source<'a>(pub Option<&'a str>);

impl Source<'_> {
    /// `line` 行目（1 から数える）の error を作る。
    pub fn err(self, line: usize, msg: &str) -> Error {
        match self.0 {
            Some(file) => Error::Format(format!("{file} line {line}: {msg}")),
            None => Error::Format(format!("line {line}: {msg}")),
        }
    }
}

/// 読む対象の行を、1 から数えた行番号と組にして返す。空行と、`;` か `#` で始まる注記の行は飛ばす。
pub(super) fn records(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.lines().enumerate().filter_map(|(i, line)| {
        let head = line.trim_start_matches(is_sep);
        let skip = head.trim().is_empty() || head.starts_with(';') || head.starts_with('#');
        (!skip).then_some((i + 1, line))
    })
}

/// 行を列に分ける。
pub(super) fn fields(line: &str) -> Vec<&str> {
    line.split(is_sep).filter(|f| !f.is_empty()).collect()
}

/// 先頭の `n` 列と、その後ろの残り全部に分ける。残りは行末の空白を削る。
pub(super) fn split_head(line: &str, n: usize) -> (Vec<&str>, &str) {
    let mut cols = Vec::with_capacity(n);
    let mut rest = line.trim_start_matches(is_sep);
    while cols.len() < n && !rest.is_empty() {
        let end = rest.find(is_sep).unwrap_or(rest.len());
        let (col, tail) = rest.split_at(end);
        cols.push(col);
        rest = tail.trim_start_matches(is_sep);
    }
    (cols, rest.trim_end_matches(is_sep))
}

/// 秒の列を時刻にする。`12`、`12.345`、`1.2e1` を受け、マイクロ秒に丸める。
pub(super) fn seconds(value: &str, column: &str, src: Source<'_>, line: usize) -> Result<Time> {
    value
        .parse::<f64>()
        .ok()
        .filter(|secs| secs.is_finite() && *secs >= 0.0)
        .and_then(Time::from_secs_f64)
        .ok_or_else(|| {
            src.err(
                line,
                &format!("`{column}` must be 0 or more seconds, got `{value}`"),
            )
        })
}

/// 始まりに長さを足して終わりの時刻にする。マイクロ秒の整数で足す。
pub(super) fn end_of(start: Time, duration: Time, src: Source<'_>, line: usize) -> Result<Time> {
    start
        .as_micros()
        .checked_add(duration.as_micros())
        .map(Time::from_micros)
        .ok_or_else(|| src.err(line, "end time is out of range"))
}

/// 時刻を、末尾の 0 を削った秒の 10 進数で書く（`1.25`、`3`）。
pub(super) fn format_secs(time: Time) -> String {
    let micros = time.as_micros();
    let sign = if micros < 0 { "-" } else { "" };
    let abs = micros.unsigned_abs();
    let (secs, frac) = (abs / 1_000_000, abs % 1_000_000);
    if frac == 0 {
        format!("{sign}{secs}")
    } else {
        let frac = format!("{frac:06}");
        format!("{sign}{secs}.{}", frac.trim_end_matches('0'))
    }
}

/// 書き出す列の値を確かめる。空と、空白を含む値は列がずれるので error にする。
pub(super) fn check_column<'a>(value: &'a str, key: &str, index: usize) -> Result<&'a str> {
    if value.is_empty() || value.chars().any(char::is_whitespace) {
        return Err(Error::Format(format!(
            "segment {index}: `{key}` must be non-empty and contain no whitespace, got `{value}`"
        )));
    }
    Ok(value)
}

/// 書き出しで必ず要る始まりと終わりの時刻を取り出す。終わりが始まりより前なら error。
pub(super) fn required_span(seg: &Segment, index: usize) -> Result<(Time, Time)> {
    let missing = |key: &str| Error::Format(format!("segment {index}: missing key `{key}`"));
    let start = seg.start_time.ok_or_else(|| missing("start_time"))?;
    let end = seg.end_time.ok_or_else(|| missing("end_time"))?;
    if end < start {
        return Err(Error::Format(format!(
            "segment {index}: end_time is before start_time"
        )));
    }
    Ok((start, end))
}

/// 書き出しで必ず要る話者を取り出す。
pub(super) fn required_speaker(seg: &Segment, index: usize) -> Result<&str> {
    let speaker = seg
        .speaker
        .as_deref()
        .ok_or_else(|| Error::Format(format!("segment {index}: missing key `speaker`")))?;
    check_column(speaker, "speaker", index)
}

/// 書き出す channel。`extra["channel"]` が無ければ `1`。
pub(super) fn channel(seg: &Segment, index: usize) -> Result<String> {
    match seg.extra.get("channel") {
        None => Ok("1".into()),
        Some(Value::String(s)) => check_column(s, "channel", index).map(str::to_string),
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(_) => Err(Error::Format(format!(
            "segment {index}: `channel` must be a string or a number"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_skip_blank_and_comment_lines() {
        let text = "a\n\n  \t\n;; note\n  # note\nb ; c\n";
        let got: Vec<_> = records(text).collect();
        assert_eq!(got, [(1, "a"), (6, "b ; c")]);
    }

    #[test]
    fn fields_split_on_space_and_tab_only() {
        assert_eq!(fields(" a\t b  c\u{3000}d "), ["a", "b", "c\u{3000}d"]);
    }

    #[test]
    fn split_head_keeps_inner_spaces_of_rest() {
        assert_eq!(
            split_head("a  b\tc  x  y \t", 3),
            (vec!["a", "b", "c"], "x  y")
        );
        assert_eq!(split_head("a b", 3), (vec!["a", "b"], ""));
    }

    #[test]
    fn seconds_accept_decimal_and_exponent() {
        let src = Source(None);
        let cases = [
            ("12", 12_000_000),
            ("12.345", 12_345_000),
            ("1.2e1", 12_000_000),
        ];
        for (value, micros) in cases {
            assert_eq!(
                seconds(value, "t", src, 1),
                Ok(Time::from_micros(micros)),
                "{value}"
            );
        }
        for value in ["-1", "abc", "inf", "NaN", "<NA>"] {
            assert!(seconds(value, "t", src, 1).is_err(), "{value}");
        }
    }

    #[test]
    fn error_names_file_and_line() {
        let err = Source(Some("a.stm")).err(3, "bad");
        assert_eq!(err, Error::Format("a.stm line 3: bad".into()));
    }

    #[test]
    fn format_secs_trims_zeros() {
        assert_eq!(format_secs(Time::from_micros(1_250_000)), "1.25");
        assert_eq!(format_secs(Time::from_micros(3_000_000)), "3");
        assert_eq!(format_secs(Time::from_micros(1)), "0.000001");
        assert_eq!(format_secs(Time::from_micros(-500_000)), "-0.5");
    }
}
