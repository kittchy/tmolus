//! WER と CER。session 内の発話を 1 本につないで比べる。話者は見ない。

use super::{Metric, Requirements, SessionContext, SessionScore, Stream, TextScore, resolve};
use crate::Result;
use crate::align::{self, SessionAlignment};
use crate::io::validate::{Side, Warning};
use crate::model::{Segment, Time};
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab};

/// WER または CER。どちらになるかは tokenizer で決まる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ErrorRate {
    /// text の正規化
    pub normalizer: Normalizer,
    /// token の単位。`Word` なら WER、`Char` なら CER
    pub tokenizer: Tokenizer,
}

impl ErrorRate {
    /// 既定の設定の WER を作る。
    pub fn wer(normalizer: Normalizer) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Word,
        }
    }

    /// CER を作る。
    pub fn cer(normalizer: Normalizer, cer_space: CerSpace) -> Self {
        Self {
            normalizer,
            tokenizer: Tokenizer::Char(cer_space),
        }
    }
}

impl Metric for ErrorRate {
    fn name(&self) -> &str {
        match self.tokenizer {
            Tokenizer::Word => "wer",
            Tokenizer::Char(_) => "cer",
        }
    }

    fn requires(&self) -> Requirements {
        Requirements {
            words: true,
            ..Requirements::default()
        }
    }

    fn signature(&self) -> String {
        text_signature("", self.normalizer, self.tokenizer, None)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let (reference, hypothesis, _, warnings) = self.streams(ctx)?;
        Ok(SessionScore::Text(TextScore {
            counts: align::counts(&reference.ids, &hypothesis.ids),
            assignment: None,
            segment_assignment: None,
            warnings,
        }))
    }

    fn align(&self, ctx: &SessionContext<'_>) -> Result<SessionAlignment> {
        let (reference, hypothesis, vocab, warnings) = self.streams(ctx)?;
        let alignment = align::align(&reference.ids, &hypothesis.ids);
        let ops = resolve(&alignment.ops, &reference, &hypothesis, &vocab)?;
        Ok(SessionAlignment {
            session_id: ctx.session_id.into(),
            counts: alignment.counts(),
            assignment: None,
            lines: align::lines(ops),
            reference: ctx.reference.to_vec(),
            hypothesis: ctx.hypothesis.to_vec(),
            warnings,
        })
    }
}

impl ErrorRate {
    /// ref と hyp を、それぞれ発話を順に並べた 1 本の token の列にする。
    fn streams(&self, ctx: &SessionContext<'_>) -> Result<(Stream, Stream, Vocab, Vec<Warning>)> {
        let mut warnings = Vec::new();
        let mut vocab = Vocab::new();
        let mut one = |segments: &[Segment], side: Side| -> Result<Stream> {
            let (ordered, overlap) = order(segments);
            if overlap {
                warnings.push(Warning::SegmentOverlap {
                    side,
                    session_id: ctx.session_id.into(),
                });
            }
            Stream::new(
                segments,
                &ordered,
                self.normalizer,
                self.tokenizer,
                &mut vocab,
            )
        };
        let reference = one(ctx.reference, Side::Reference)?;
        let hypothesis = one(ctx.hypothesis, Side::Hypothesis)?;
        Ok((reference, hypothesis, vocab, warnings))
    }
}

/// text の指標の signature を作る。`prefix` は `cp` のように指標の名前の前に付ける文字列。
/// `time` は tcp 系だけが渡す、collar と単語の時刻の使い方（`segment`・`word`・`mixed`）。
pub(super) fn text_signature(
    prefix: &str,
    normalizer: Normalizer,
    tokenizer: Tokenizer,
    time: Option<(Time, &str)>,
) -> String {
    let (name, tok) = match tokenizer {
        Tokenizer::Word => ("WER", "word"),
        Tokenizer::Char(CerSpace::Ignore) => ("CER", "char"),
        Tokenizer::Char(CerSpace::Count) => ("CER", "char+space"),
    };
    let collar = time.map_or_else(String::new, |(c, timing)| {
        format!(" | collar={}s | timing={timing}", secs(c))
    });
    format!(
        "{prefix}{name} | tok={tok} | norm={}{collar} | tmolus {}",
        normalizer.name(),
        env!("CARGO_PKG_VERSION")
    )
}

/// 時刻を秒の 10 進数にする。小数は 1 桁以上、末尾の 0 は省く。例: `5.0`、`0.25`
fn secs(t: Time) -> String {
    let micros = t.as_micros();
    let sign = if micros < 0 { "-" } else { "" };
    let micros = micros.unsigned_abs();
    let frac = format!("{:06}", micros % 1_000_000);
    let frac = frac.trim_end_matches('0');
    let frac = if frac.is_empty() { "0" } else { frac };
    format!("{sign}{}.{frac}", micros / 1_000_000)
}

/// 発話を `start_time` の順に並べた、元の番号の列を返す。1 つでも `start_time` が無ければ入力の順のまま。
/// 始まりと終わりの時刻がそろっていて、どこかの発話どうしが重なれば `true` も返す。
/// 端が接するだけなら重ならない。
pub(super) fn order(segments: &[Segment]) -> (Vec<usize>, bool) {
    let mut ordered: Vec<usize> = (0..segments.len()).collect();
    if segments.iter().any(|s| s.start_time.is_none()) {
        return (ordered, false);
    }
    ordered.sort_by_key(|&i| segments[i].start_time);
    if segments.iter().any(|s| s.end_time.is_none()) {
        return (ordered, false);
    }
    let mut overlap = false;
    let mut last_end = None;
    for &i in &ordered {
        let seg = &segments[i];
        // let chain は rust-version の 1.85 で使えないので if let の中で判定する
        if let (Some(end), Some(start)) = (last_end, seg.start_time) {
            overlap |= start < end;
        }
        last_end = last_end.max(seg.end_time);
    }
    (ordered, overlap)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::model::{Counts, Time};

    fn seg(words: &str, time: Option<(i64, i64)>) -> Segment {
        Segment {
            session_id: "s".into(),
            speaker: None,
            start_time: time.map(|t| Time::from_micros(t.0)),
            end_time: time.map(|t| Time::from_micros(t.1)),
            words: Some(words.into()),
            labels: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    fn run(metric: ErrorRate, reference: &[Segment], hypothesis: &[Segment]) -> TextScore {
        let ctx = SessionContext {
            session_id: "s",
            reference,
            hypothesis,
        };
        match metric.score(&ctx).unwrap() {
            SessionScore::Text(score) => score,
            SessionScore::Der(_) => unreachable!(),
        }
    }

    #[test]
    fn segments_are_joined_in_start_time_order() {
        let reference = [seg("c d", Some((2, 3))), seg("a b", Some((0, 1)))];
        let hypothesis = [seg("a b c d", Some((0, 3)))];
        let score = run(ErrorRate::wer(Normalizer::NONE), &reference, &hypothesis);
        assert_eq!(
            score.counts,
            Counts {
                n: 4,
                ..Counts::default()
            }
        );
        assert!(score.warnings.is_empty());
    }

    #[test]
    fn input_order_is_kept_without_times() {
        let reference = [seg("いう", None), seg("あ", Some((0, 1)))];
        let hypothesis = [seg("いうあ", None)];
        let score = run(
            ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore),
            &reference,
            &hypothesis,
        );
        assert_eq!(score.counts.errors(), 0);
        assert_eq!(score.counts.n, 3);
    }

    #[test]
    fn overlapping_segments_warn() {
        let reference = [seg("a", Some((0, 10))), seg("b", Some((5, 6)))];
        let hypothesis = [seg("a", Some((0, 5))), seg("b", Some((5, 6)))];
        let score = run(ErrorRate::wer(Normalizer::NONE), &reference, &hypothesis);
        assert_eq!(
            score.warnings,
            [Warning::SegmentOverlap {
                side: Side::Reference,
                session_id: "s".into()
            }]
        );
    }

    #[test]
    fn missing_end_time_skips_overlap_check() {
        let mut first = seg("a", Some((0, 10)));
        first.end_time = None;
        let reference = [seg("b", Some((5, 6))), first];
        let hypothesis = [seg("a b", None)];
        let score = run(ErrorRate::wer(Normalizer::NONE), &reference, &hypothesis);
        assert_eq!(score.counts.errors(), 0);
        assert!(score.warnings.is_empty());
    }

    #[test]
    fn signature_lists_settings_in_fixed_order() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            ErrorRate::wer(Normalizer::NONE).signature(),
            format!("WER | tok=word | norm=none | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::cer(Normalizer::NFKC, CerSpace::Count).signature(),
            format!("CER | tok=char+space | norm=nfkc | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::wer(Normalizer::CUSTOM).signature(),
            format!("WER | tok=word | norm=custom | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::cer(Normalizer::NONE, CerSpace::Ignore).name(),
            "cer"
        );
    }
}
