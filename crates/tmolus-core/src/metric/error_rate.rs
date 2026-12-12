//! WER と CER。session 内の発話を 1 本につないで比べる。話者は見ない。

use super::{Metric, Requirements, SessionContext, SessionScore, TextScore};
use crate::Result;
use crate::align;
use crate::io::validate::{Side, Warning};
use crate::model::Segment;
use crate::text::{CerSpace, Normalizer, Tokenizer, Vocab, tokenize};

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
        text_signature("", self.normalizer, self.tokenizer)
    }

    fn score(&self, ctx: &SessionContext<'_>) -> Result<SessionScore> {
        let mut warnings = Vec::new();
        let mut vocab = Vocab::new();
        let mut ids = |segments: &[Segment], side: Side| -> Result<Vec<u32>> {
            let (ordered, overlap) = order(segments);
            if overlap {
                warnings.push(Warning::SegmentOverlap {
                    side,
                    session_id: ctx.session_id.into(),
                });
            }
            let tokens = tokenize(&ordered, self.normalizer, self.tokenizer, &mut vocab)?;
            Ok(tokens.into_iter().map(|t| t.id).collect())
        };
        let reference = ids(ctx.reference, Side::Reference)?;
        let hypothesis = ids(ctx.hypothesis, Side::Hypothesis)?;
        Ok(SessionScore::Text(TextScore {
            counts: align::counts(&reference, &hypothesis),
            assignment: None,
            warnings,
        }))
    }
}

/// text の指標の signature を作る。`prefix` は `cp` のように指標の名前の前に付ける文字列。
pub(super) fn text_signature(prefix: &str, normalizer: Normalizer, tokenizer: Tokenizer) -> String {
    let (name, tok) = match tokenizer {
        Tokenizer::Word => ("WER", "word"),
        Tokenizer::Char(CerSpace::Ignore) => ("CER", "char"),
        Tokenizer::Char(CerSpace::Count) => ("CER", "char+space"),
    };
    let norm = match normalizer {
        Normalizer::None => "none",
        Normalizer::Nfkc => "nfkc",
        Normalizer::Custom => "custom",
    };
    format!(
        "{prefix}{name} | tok={tok} | norm={norm} | tmolus {}",
        env!("CARGO_PKG_VERSION")
    )
}

/// 発話を `start_time` の順に並べる。1 つでも `start_time` が無ければ入力の順のまま。
/// 始まりと終わりの時刻がそろっていて、どこかの発話どうしが重なれば `true` も返す。
/// 端が接するだけなら重ならない。
pub(super) fn order(segments: &[Segment]) -> (Vec<Segment>, bool) {
    let mut ordered = segments.to_vec();
    if ordered.iter().any(|s| s.start_time.is_none()) {
        return (ordered, false);
    }
    ordered.sort_by_key(|s| s.start_time);
    if ordered.iter().any(|s| s.end_time.is_none()) {
        return (ordered, false);
    }
    let mut overlap = false;
    let mut last_end = None;
    for seg in &ordered {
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
        let score = run(ErrorRate::wer(Normalizer::None), &reference, &hypothesis);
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
            ErrorRate::cer(Normalizer::None, CerSpace::Ignore),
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
        let score = run(ErrorRate::wer(Normalizer::None), &reference, &hypothesis);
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
        let score = run(ErrorRate::wer(Normalizer::None), &reference, &hypothesis);
        assert_eq!(score.counts.errors(), 0);
        assert!(score.warnings.is_empty());
    }

    #[test]
    fn signature_lists_settings_in_fixed_order() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            ErrorRate::wer(Normalizer::None).signature(),
            format!("WER | tok=word | norm=none | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::cer(Normalizer::Nfkc, CerSpace::Count).signature(),
            format!("CER | tok=char+space | norm=nfkc | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::wer(Normalizer::Custom).signature(),
            format!("WER | tok=word | norm=custom | tmolus {version}")
        );
        assert_eq!(
            ErrorRate::cer(Normalizer::None, CerSpace::Ignore).name(),
            "cer"
        );
    }
}
