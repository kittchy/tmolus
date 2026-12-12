//! NIST の RTTM の読み書き。列の解釈は DD 3 章。`SPEAKER` の行だけを読む。

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Map;

use super::text::{self, Source};
use crate::model::{Segment, Time};
use crate::{Error, Result};

/// RTTM の文字列を読む。`SPEAKER` 以外の type の行は飛ばし、その行数を一緒に返す。
pub(super) fn parse(input: &str, src: Source<'_>) -> Result<(Vec<Segment>, usize)> {
    let mut segments = Vec::new();
    let mut skipped = 0;
    for (line, record) in text::records(input) {
        let cols = text::fields(record);
        let (kind, file, channel, begin, duration, name) = match cols.as_slice() {
            [kind, file, channel, begin, duration, _, _, name, _]
            | [kind, file, channel, begin, duration, _, _, name, _, _] => {
                (*kind, *file, *channel, *begin, *duration, *name)
            }
            _ => {
                return Err(src.err(
                    line,
                    &format!("expected 9 or 10 columns, got {}", cols.len()),
                ));
            }
        };
        if !kind.eq_ignore_ascii_case("SPEAKER") {
            skipped += 1;
            continue;
        }
        let start = text::seconds(begin, "tbeg", src, line)?;
        let duration = text::seconds(duration, "tdur", src, line)?;
        let mut extra = Map::new();
        // channel 1 は持たない（MeetEval と同じ）。書き出しで無ければ 1 に戻る
        if channel != "1" {
            extra.insert("channel".into(), channel.into());
        }
        segments.push(Segment {
            session_id: file.to_string(),
            speaker: Some(name.to_string()),
            start_time: Some(start),
            end_time: Some(text::end_of(start, duration, src, line)?),
            words: None,
            labels: BTreeMap::new(),
            extra,
        });
    }
    Ok((segments, skipped))
}

/// RTTM の文字列にする。1 segment を 10 列の `SPEAKER` の 1 行にし、入力の順を保つ。words は書かない。
pub(super) fn to_string(segments: &[Segment]) -> Result<String> {
    let mut out = String::new();
    for (i, seg) in segments.iter().enumerate() {
        let session = text::check_column(&seg.session_id, "session_id", i)?;
        let channel = text::channel(seg, i)?;
        let speaker = text::required_speaker(seg, i)?;
        let (start, end) = text::required_span(seg, i)?;
        let duration = end
            .as_micros()
            .checked_sub(start.as_micros())
            .map(Time::from_micros)
            .ok_or_else(|| Error::Format(format!("segment {i}: duration is out of range")))?;
        // String への書き込みは失敗しない
        let _ = writeln!(
            out,
            "SPEAKER {session} {channel} {} {} <NA> <NA> {speaker} <NA> <NA>",
            text::format_secs(start),
            text::format_secs(duration)
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_lines_become_segments() {
        let input = "SPKR-INFO ES2004a 1 <NA> <NA> <NA> unknown A <NA> <NA>\n\
            SPEAKER ES2004a 1 12.30 3.52 <NA> <NA> A <NA> <NA>\n\
            speaker ES2004a 2 0.1 0.2 <NA> <NA> B <NA>\n\
            SPEAKER ES2004a 1 5 0 <NA> <NA> C <NA> <NA>\n";
        let (segments, skipped) = parse(input, Source(None)).unwrap();
        assert_eq!(skipped, 1);
        assert_eq!(segments.len(), 3);
        let a = &segments[0];
        assert_eq!(a.session_id, "ES2004a");
        assert_eq!(a.speaker.as_deref(), Some("A"));
        assert_eq!(a.start_time, Some(Time::from_micros(12_300_000)));
        assert_eq!(a.end_time, Some(Time::from_micros(15_820_000)));
        assert_eq!(a.words, None);
        assert!(a.extra.is_empty());
        // 9 列の行（Kaldi）と、channel が 1 でない行
        assert_eq!(segments[1].extra["channel"], "2");
        // tdur が 0 の行も読む
        assert_eq!(segments[2].start_time, segments[2].end_time);
    }

    #[test]
    fn invalid_lines_are_errors_with_line_number() {
        let src = Source(Some("hyp.rttm"));
        for (input, needle) in [
            (
                "SPEAKER s 1 0 1 <NA> <NA> A\n",
                "hyp.rttm line 1: expected 9 or 10",
            ),
            (
                "SPEAKER s 1 0 1 <NA> <NA> A <NA> <NA> x\n",
                "hyp.rttm line 1: expected 9 or 10",
            ),
            ("SPEAKER s 1 0 <NA> <NA> <NA> A <NA> <NA>\n", "`tdur`"),
            ("SPEAKER s 1 0 -1 <NA> <NA> A <NA> <NA>\n", "`tdur`"),
            ("SPEAKER s 1 x 1 <NA> <NA> A <NA> <NA>\n", "`tbeg`"),
        ] {
            assert!(
                matches!(parse(input, src), Err(Error::Format(m)) if m.contains(needle)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn write_round_trips() {
        let input = "SPEAKER s 1 12.3 3.52 <NA> <NA> A <NA> <NA>\n\
            SPEAKER s 2 0 0.5 <NA> <NA> B <NA> <NA>\n";
        let (segments, _) = parse(input, Source(None)).unwrap();
        let written = to_string(&segments).unwrap();
        assert_eq!(written, input);
    }

    #[test]
    fn write_ignores_words_and_rejects_reversed_times() {
        let (mut segments, _) =
            parse("SPEAKER s 1 1 1 <NA> <NA> A <NA> <NA>\n", Source(None)).unwrap();
        segments[0].words = Some("hello".into());
        assert_eq!(
            to_string(&segments).unwrap(),
            "SPEAKER s 1 1 1 <NA> <NA> A <NA> <NA>\n"
        );
        segments[0].end_time = Some(Time::from_micros(0));
        assert!(matches!(to_string(&segments), Err(Error::Format(m)) if m.contains("before")));
        segments[0].start_time = Some(Time::from_micros(i64::MIN));
        segments[0].end_time = Some(Time::from_micros(i64::MAX));
        assert!(
            matches!(to_string(&segments), Err(Error::Format(m)) if m.contains("out of range"))
        );
        segments[0].speaker = Some("A B".into());
        assert!(matches!(to_string(&segments), Err(Error::Format(m)) if m.contains("`speaker`")));
    }
}
