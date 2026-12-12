//! 評価区間（UEM）。DER で採点する時間の範囲を session ごとに持つ。
//!
//! UEM の file は 1 行 1 区間の text で、列は `<file> <channel> <begin> <end>`。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::io::text::{self, Source};
use crate::model::{Span, Time};
use crate::{Error, Result};

/// session ごとの評価区間。区間は始まりの順に並び、互いに重ならない。session は 1 つ以上ある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Uem {
    sessions: BTreeMap<String, Vec<Span>>,
}

impl Uem {
    /// session の id から区間の列への対応から作る。区間は始まりの順に並べ直す。
    ///
    /// # Errors
    ///
    /// 区間の始まりが負のとき、終わりが始まり以下のとき、同じ session の区間どうしが重なるとき、
    /// 区間を 1 つも持たない session があるとき、session が 1 つも無いときは [`Error::Format`] を返す。
    pub fn new(sessions: BTreeMap<String, Vec<Span>>) -> Result<Self> {
        if sessions.is_empty() {
            return Err(Error::Format("no UEM intervals are given".into()));
        }
        let mut sessions = sessions;
        for (id, spans) in &mut sessions {
            if spans.is_empty() {
                return Err(Error::Format(format!(
                    "session `{id}` has no UEM intervals"
                )));
            }
            for span in spans.iter() {
                check_span(id, *span)?;
            }
            spans.sort_by_key(|s| (s.start, s.end));
            for pair in spans.windows(2) {
                if let [a, b] = pair {
                    if b.start < a.end {
                        return Err(Error::Format(format!(
                            "session `{id}` has overlapping UEM intervals: {}-{}s and {}-{}s",
                            a.start.as_secs_f64(),
                            a.end.as_secs_f64(),
                            b.start.as_secs_f64(),
                            b.end.as_secs_f64()
                        )));
                    }
                }
            }
        }
        Ok(Self { sessions })
    }

    /// UEM の file の中身を読む。
    ///
    /// 列は空白（space と tab）の連続で区切る。空行と、先頭の空白を除いて `;` か `#` で始まる行は
    /// 読み飛ばす。2 列目（channel）は読み捨てる。
    ///
    /// # Errors
    ///
    /// 列が 4 つでない行、時刻が秒の数値でない行があるときと、[`Uem::new`] の検証に通らないときは
    /// [`Error::Format`] を返す。行の error には行番号（1 から数える）を含める。
    pub fn parse(text: &str) -> Result<Self> {
        Self::parse_from(text, Source(None))
    }

    /// UEM の file を読む。
    ///
    /// # Errors
    ///
    /// file が読めないときと、[`Uem::parse`] が error を返すときは [`Error::Format`] を返す。
    /// error には file 名を含める。
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = fs::read_to_string(path)
            .map_err(|e| Error::Format(format!("cannot read {}: {e}", path.display())))?;
        let name = path.display().to_string();
        // Windows の editor が付ける BOM は 1 列目の一部にならないよう外す
        Self::parse_from(
            text.strip_prefix('\u{feff}').unwrap_or(&text),
            Source(Some(&name)),
        )
    }

    /// 行の規則は STM・RTTM・CTM と共通（`io::text`）。error には `src` の file 名と行番号を付ける。
    fn parse_from(text: &str, src: Source<'_>) -> Result<Self> {
        let mut sessions: BTreeMap<String, Vec<Span>> = BTreeMap::new();
        for (line, record) in text::records(text) {
            let columns = text::fields(record);
            let [session, _channel, begin, end] = columns.as_slice() else {
                return Err(src.err(
                    line,
                    &format!(
                        "expected 4 columns (file, channel, begin, end) in a UEM line, got {}",
                        columns.len()
                    ),
                ));
            };
            let span = Span {
                start: text::seconds(begin, "begin", src, line)?,
                end: text::seconds(end, "end", src, line)?,
            };
            check_span(session, span).map_err(|e| src.err(line, &message(e)))?;
            sessions
                .entry((*session).to_owned())
                .or_default()
                .push(span);
        }
        Self::new(sessions).map_err(|e| match src.0 {
            Some(file) => Error::Format(format!("{file}: {}", message(e))),
            None => e,
        })
    }

    /// session の評価区間。UEM に無い session は `None`。
    pub fn get(&self, session_id: &str) -> Option<&[Span]> {
        self.sessions.get(session_id).map(Vec::as_slice)
    }

    /// UEM にある session の id。id の順。
    pub fn session_ids(&self) -> impl Iterator<Item = &str> {
        self.sessions.keys().map(String::as_str)
    }
}

/// 秒を表す文字列（`12`、`12.345`、`1.2e1`）を時刻にする。マイクロ秒に丸める。
///
/// # Errors
///
/// 有限の数値として読めないときは [`Error::Format`] を返す。
pub fn parse_time(text: &str) -> Result<Time> {
    text.parse::<f64>()
        .map_err(|_| Error::Format(format!("`{text}` is not a number of seconds")))
        .and_then(time_from_secs)
}

/// 秒の数値を時刻にする。マイクロ秒に丸める。
///
/// # Errors
///
/// 有限でない値と、時刻の範囲に収まらない値は [`Error::Format`] を返す。
pub fn time_from_secs(secs: f64) -> Result<Time> {
    Time::from_secs_f64(secs)
        .ok_or_else(|| Error::Format(format!("`{secs}` is not a finite number of seconds")))
}

fn check_span(session: &str, span: Span) -> Result<()> {
    if span.start < Time::default() {
        return Err(Error::Format(format!(
            "session `{session}` has a UEM interval starting at a negative time {}s",
            span.start.as_secs_f64()
        )));
    }
    if span.end <= span.start {
        return Err(Error::Format(format!(
            "session `{session}` has a UEM interval ending at {}s, not after its start {}s",
            span.end.as_secs_f64(),
            span.start.as_secs_f64()
        )));
    }
    Ok(())
}

/// [`Error::Format`] の message だけを取り出す。前置きを重ねないために使う。
fn message(err: Error) -> String {
    match err {
        Error::Format(msg) | Error::Config(msg) => msg,
        other @ Error::MissingKey { .. } => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, end: f64) -> Span {
        Span {
            start: Time::from_secs_f64(start).unwrap(),
            end: Time::from_secs_f64(end).unwrap(),
        }
    }

    #[test]
    fn parses_lines_and_sorts_intervals() {
        let text = ";; comment\n\n  # another\nS2 1 620 1049.72\nS2\t1\t0.0  6e2\nS1 1 0 10\n";
        let uem = Uem::parse(text).unwrap();
        assert_eq!(uem.session_ids().collect::<Vec<_>>(), ["S1", "S2"]);
        assert_eq!(
            uem.get("S2").unwrap(),
            [span(0.0, 600.0), span(620.0, 1049.72)]
        );
        assert_eq!(uem.get("S3"), None);
    }

    #[test]
    fn rejects_wrong_columns_with_line_number() {
        let err = Uem::parse("S1 1 0 10\nS1 1 0\n").unwrap_err();
        assert!(
            matches!(&err, Error::Format(m) if m.starts_with("line 2: ")),
            "{err}"
        );
        let err = Uem::parse("S1 1 0 10 extra\n").unwrap_err();
        assert!(
            matches!(&err, Error::Format(m) if m.contains("4 columns")),
            "{err}"
        );
    }

    #[test]
    fn rejects_bad_times() {
        for text in [
            "S1 1 a 10",
            "S1 1 0 nan",
            "S1 1 -1 10",
            "S1 1 5 5",
            "S1 1 6 5",
        ] {
            let err = Uem::parse(text).unwrap_err();
            assert!(
                matches!(&err, Error::Format(m) if m.starts_with("line 1: ")),
                "{text}: {err}"
            );
        }
    }

    #[test]
    fn rejects_overlapping_intervals() {
        assert!(matches!(
            Uem::parse("S1 1 0 10\nS1 1 9 20\n"),
            Err(Error::Format(_))
        ));
        // 端が接するだけなら重なりではない
        assert!(Uem::parse("S1 1 0 10\nS1 1 10 20\n").is_ok());
    }

    #[test]
    fn rejects_session_without_intervals() {
        let sessions = BTreeMap::from([("S1".to_owned(), Vec::new())]);
        assert!(matches!(Uem::new(sessions), Err(Error::Format(_))));
        // コメントの行しか無い file も、区間が無いので error にする
        assert!(matches!(
            Uem::parse(";; only comment\n"),
            Err(Error::Format(_))
        ));
        assert!(matches!(Uem::new(BTreeMap::new()), Err(Error::Format(_))));
    }

    #[test]
    fn read_adds_file_name_to_errors() {
        let path = std::env::temp_dir().join(format!("tmolus-uem-{}.uem", std::process::id()));
        std::fs::write(&path, "\u{feff}S1 1 0 10\nS1 1 x 20\n").unwrap();
        let err = Uem::read(&path).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        let expected = format!("{} line 2: ", path.display());
        assert!(
            matches!(&err, Error::Format(m) if m.starts_with(&expected)),
            "{err}"
        );
    }
}
