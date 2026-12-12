//! NIST の CTM の読み込み。列の解釈は DD 3 章。書き出しはしない。

use std::collections::BTreeMap;

use serde_json::Map;

use super::text::{self, Source};
use crate::Result;
use crate::model::Segment;

/// CTM の文字列を読む。1 行 1 単語が 1 segment になる。`speaker` は全 segment に付ける話者。
pub(super) fn parse(input: &str, src: Source<'_>, speaker: Option<&str>) -> Result<Vec<Segment>> {
    text::records(input)
        .map(|(line, record)| {
            let cols = text::fields(record);
            let (head, confidence) = match cols.as_slice() {
                [a, b, c, d, e] => ([*a, *b, *c, *d, *e], None),
                [a, b, c, d, e, f] => ([*a, *b, *c, *d, *e], Some(*f)),
                _ => {
                    return Err(src.err(
                        line,
                        &format!("expected 5 or 6 columns, got {}", cols.len()),
                    ));
                }
            };
            let [file, channel, begin, duration, word] = head;
            let start = text::seconds(begin, "begin", src, line)?;
            let duration = text::seconds(duration, "duration", src, line)?;
            let mut extra = Map::new();
            extra.insert("channel".into(), channel.into());
            if let Some(confidence) = confidence {
                extra.insert("confidence".into(), confidence.into());
            }
            Ok(Segment {
                session_id: file.to_string(),
                speaker: speaker.map(str::to_string),
                start_time: Some(start),
                end_time: Some(text::end_of(start, duration, src, line)?),
                words: Some(word.to_string()),
                labels: BTreeMap::new(),
                extra,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::model::Time;

    #[test]
    fn each_line_is_one_word() {
        let input = "ES2004a 1 12.30 0.41 okay 0.93\nES2004a 1 12.71 0.2 let's\n";
        let segments = parse(input, Source(None), Some("spk1")).unwrap();
        assert_eq!(segments.len(), 2);
        let a = &segments[0];
        assert_eq!(a.session_id, "ES2004a");
        assert_eq!(a.speaker.as_deref(), Some("spk1"));
        assert_eq!(a.start_time, Some(Time::from_micros(12_300_000)));
        assert_eq!(a.end_time, Some(Time::from_micros(12_710_000)));
        assert_eq!(a.words.as_deref(), Some("okay"));
        assert_eq!(a.extra["channel"], "1");
        assert_eq!(a.extra["confidence"], "0.93");
        assert!(!segments[1].extra.contains_key("confidence"));
    }

    #[test]
    fn invalid_lines_are_errors_with_line_number() {
        let src = Source(Some("spk1.ctm"));
        for (input, needle) in [
            ("s 1 0 1\n", "spk1.ctm line 1: expected 5 or 6"),
            ("s 1 0 1 a 0.9 x\n", "spk1.ctm line 1: expected 5 or 6"),
            ("s 1 0 -1 a\n", "`duration`"),
            ("s 1 x 1 a\n", "`begin`"),
        ] {
            assert!(
                matches!(parse(input, src, None), Err(Error::Format(m)) if m.contains(needle)),
                "{input:?}"
            );
        }
    }
}
