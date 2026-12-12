//! NIST の STM の読み書き。列の解釈は DD 3 章（MeetEval 0.4.3 に準拠）。

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Map;

use super::text::{self, Source};
use crate::model::{Segment, Words};
use crate::{Error, Result};

/// transcript の先頭に label（`<o,f0,male>` の形）がある行の数と、最初の行番号。
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct LabelLines {
    pub count: usize,
    pub first_line: Option<usize>,
}

/// STM の文字列を読む。1 行が 1 segment になる。label のある行も transcript として読み、数えて返す。
pub(super) fn parse(input: &str, src: Source<'_>) -> Result<(Vec<Segment>, LabelLines)> {
    let mut labels = LabelLines::default();
    let segments = text::records(input)
        .map(|(line, record)| {
            let (cols, transcript) = text::split_head(record, 5);
            let [file, channel, speaker, begin, end] = cols.as_slice() else {
                return Err(src.err(
                    line,
                    "expected at least 5 columns: filename channel speaker begin end",
                ));
            };
            if transcript.split([' ', '\t']).next().is_some_and(is_label) {
                labels.count += 1;
                labels.first_line.get_or_insert(line);
            }
            let mut extra = Map::new();
            extra.insert("channel".into(), (*channel).into());
            Ok(Segment {
                session_id: (*file).to_string(),
                speaker: Some((*speaker).to_string()),
                start_time: Some(text::seconds(begin, "begin", src, line)?),
                end_time: Some(text::seconds(end, "end", src, line)?),
                words: Some(transcript.into()),
                labels: BTreeMap::new(),
                extra,
            })
        })
        .collect::<Result<_>>()?;
    Ok((segments, labels))
}

/// NIST の STM の label の形か。`<` で始まり `>` で終わり、`,` を含む（`<unk>` は含まない）。
fn is_label(token: &str) -> bool {
    token.len() > 2 && token.starts_with('<') && token.ends_with('>') && token.contains(',')
}

/// STM の文字列にする。1 segment を 1 行にし、入力の順を保つ。
pub(super) fn to_string(segments: &[Segment]) -> Result<String> {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        let session = text::check_column(&seg.session_id, "session_id", i)?;
        // 行頭の列なので、`;` か `#` で始まると読み直すときに注記の行として飛ばされる
        if session.starts_with([';', '#']) {
            return Err(Error::Format(format!(
                "segment {i}: `session_id` must not start with `;` or `#` in STM, got `{session}`"
            )));
        }
        let channel = text::channel(seg, i)?;
        let speaker = text::required_speaker(seg, i)?;
        let (start, end) = text::required_span(seg, i)?;
        let words = seg.words.as_ref().map(Words::text).unwrap_or_default();
        if words.contains(['\n', '\r']) {
            return Err(Error::Format(format!(
                "segment {i}: `words` must not contain a line break"
            )));
        }
        // String への書き込みは失敗しない
        let _ = write!(
            out,
            "{session} {channel} {speaker} {} {}",
            text::format_secs(start),
            text::format_secs(end)
        );
        if !words.is_empty() {
            out.push(' ');
            out.push_str(&words);
        }
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Time;

    const SAMPLE: &str = ";; sclite note\n\
        ES2004a 1 A 12.30 15.82 okay  let's start \n\
        ES2004a\t2\tB\t16\t17\n";

    #[test]
    fn columns_go_to_fields() {
        let segments = parse(SAMPLE, Source(None)).unwrap().0;
        assert_eq!(segments.len(), 2);
        let a = &segments[0];
        assert_eq!(a.session_id, "ES2004a");
        assert_eq!(a.speaker.as_deref(), Some("A"));
        assert_eq!(a.start_time, Some(Time::from_micros(12_300_000)));
        assert_eq!(a.end_time, Some(Time::from_micros(15_820_000)));
        assert_eq!(a.words, Some("okay  let's start".into()));
        assert_eq!(a.extra["channel"], "1");
        // transcript が無い行は空文字列
        assert_eq!(segments[1].words, Some("".into()));
        assert_eq!(segments[1].extra["channel"], "2");
    }

    #[test]
    fn label_column_is_part_of_transcript_and_counted() {
        let input = "s 1 A 0 1 <unk> a\ns 1 A 1 2 <o,f0,male> hello\ns 1 A 2 3 <O,F,00>\n";
        let (segments, labels) = parse(input, Source(None)).unwrap();
        assert_eq!(segments[1].words, Some("<o,f0,male> hello".into()));
        assert_eq!(
            labels,
            LabelLines {
                count: 2,
                first_line: Some(2)
            }
        );
    }

    #[test]
    fn invalid_lines_are_errors_with_line_number() {
        let src = Source(Some("ref.stm"));
        for (input, needle) in [
            ("\ns 1 A 0\n", "ref.stm line 2: expected at least 5 columns"),
            ("s 1 A x 1\n", "ref.stm line 1: `begin`"),
            ("s 1 A 0 -1\n", "ref.stm line 1: `end`"),
        ] {
            assert!(
                matches!(parse(input, src), Err(Error::Format(m)) if m.starts_with(needle)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn write_round_trips() {
        let segments = parse(SAMPLE, Source(None)).unwrap().0;
        let written = to_string(&segments).unwrap();
        assert_eq!(
            written,
            "ES2004a 1 A 12.3 15.82 okay  let's start\nES2004a 2 B 16 17\n"
        );
        assert_eq!(parse(&written, Source(None)).unwrap().0, segments);
    }

    #[test]
    fn write_without_channel_uses_1() {
        let mut segments = parse("s 1 A 0 1 a\n", Source(None)).unwrap().0;
        segments[0].extra.clear();
        assert_eq!(to_string(&segments).unwrap(), "s 1 A 0 1 a\n");
        segments[0].extra.insert("channel".into(), 3.into());
        assert_eq!(to_string(&segments).unwrap(), "s 3 A 0 1 a\n");
    }

    #[test]
    fn write_rejects_what_stm_cannot_hold() {
        let base = parse("s 1 A 0 1 a\n", Source(None)).unwrap().0;
        type Change = fn(&mut Segment);
        let cases: [(&str, Change); 9] = [
            ("`session_id`", |s| s.session_id = "a b".into()),
            ("must not start with", |s| s.session_id = "#1".into()),
            ("must not start with", |s| s.session_id = ";x".into()),
            ("`speaker`", |s| s.speaker = Some(String::new())),
            ("missing key `speaker`", |s| s.speaker = None),
            ("missing key `start_time`", |s| s.start_time = None),
            ("line break", |s| s.words = Some("a\nb".into())),
            ("before start_time", |s| {
                s.start_time = Some(Time::from_micros(2_000_000))
            }),
            ("`channel`", |s| {
                s.extra.insert("channel".into(), true.into());
            }),
        ];
        for (needle, change) in cases {
            let mut segments = base.clone();
            change(&mut segments[0]);
            assert!(
                matches!(to_string(&segments), Err(Error::Format(m)) if m.starts_with("segment 0:") && m.contains(needle)),
                "{needle}"
            );
        }
    }
}
